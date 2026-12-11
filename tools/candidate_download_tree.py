"""Prepare a download-only Git commit for a portable candidate that passed extracted-EXE QA. No push."""

import argparse
import hashlib
import io
import json
import re
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def git(*args, data=None):
    return subprocess.run(["git", *args], cwd=ROOT, input=data, stdout=subprocess.PIPE, check=True).stdout


def digest(data):
    return hashlib.sha256(data).hexdigest()


def prepare(folder, receipt_file):
    receipt = json.loads(receipt_file.read_bytes())
    commit = receipt["verification_commit"]
    if not re.fullmatch(r"[a-f0-9]{40}", commit) or receipt["actual_extraction"] is not True:
        raise ValueError("Missing an immutable extracted-EXE verification receipt")
    raw = git("show", f"{commit}:docs/verification.json")
    proof = json.loads(raw)
    version = proof["version"].removeprefix("HarborDesk Dock ")
    if not re.fullmatch(r"\d+\.\d+\.\d+-preview\.\d+", version) or proof["distribution"] != "candidate":
        raise ValueError("Expected a candidate verification record")
    native = proof["native_suite"]
    if not (proof["clean_source_binary_identical"] is True and native["passed"] is True
            and native["cases"] and all(v["passed"] is True and v["exit_code"] == 0 for v in native["cases"].values())
            and sorted(native["cases"]) == receipt["passed_cases"]
            and proof["product_source_commit"] == receipt["product_commit"]
            and native["previous_sha256"] == receipt["tested_previous_sha256"]
            and proof["binary_sha256"] == native["exe_sha256"] == receipt["exe_sha256"]):
        raise ValueError("Receipt and frozen test record disagree")

    binary = f"HarborDock-{version}-windows-x64-candidate.zip"
    source = f"HarborDock-{version}-source-candidate.zip"
    files = {name: (folder / name).read_bytes() for name in (binary, source)}
    sums = {n: digest(b) for n, b in files.items()}
    if sums != receipt["archives"]:
        raise ValueError("Archive bytes do not match the actual extraction receipt")
    for name, proof_path in [(binary, "docs/verification.json"), (source, f"HarborDesk-{version}/docs/verification.json")]:
        with zipfile.ZipFile(io.BytesIO(files[name])) as z:
            if z.testzip() or z.comment.decode("ascii") != commit or json.loads(z.read(proof_path)) != proof:
                raise ValueError(f"Verification mismatch inside {name}")
            if name == binary and digest(z.read("HarborDock.exe")) != receipt["exe_sha256"]:
                raise ValueError("Packaged EXE does not match the receipt")
    files["SHA256SUMS.txt"] = "".join(f"{sums[n]}  {n}\n" for n in sorted(sums)).encode("ascii")
    keys = ("verification_commit", "product_commit", "actual_extraction", "exe_sha256", "tested_previous_sha256", "passed_cases", "archives")
    files["portable-receipt.json"] = (json.dumps({k: receipt[k] for k in keys}, ensure_ascii=False, indent=2) + "\n").encode()
    for name in ("LICENSE", "NOTICE.md"):
        files[name] = git("show", f"{commit}:{name}")
    files["README.md"] = (f"# HarborDock {version} · Windows x64 候选\n\n"
        f"[便携 ZIP]({binary}) · [对应源码 ZIP]({source}) · [SHA-256](SHA256SUMS.txt) · [解压件回执](portable-receipt.json)\n\n"
        "解压便携 ZIP，双击 `HarborDock.exe`。使用方法见包内《使用说明》。\n\n"
        f"产品提交 `{receipt['product_commit']}`，验收提交 `{commit}`。本候选在 Windows 10 上实测。\n").encode()
    rows = []
    for n, b in sorted(files.items()):
        blob = git("hash-object", "-w", "--stdin", data=b).decode().strip()
        rows.append(f"100644 blob {blob}\t{n}\n")
    tree = git("mktree", data="".join(rows).encode("ascii")).decode().strip()
    return git("commit-tree", tree, "-m", f"Downloadable {version} candidate and matching verified source").decode().strip()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("receipt", type=Path)
    a = p.parse_args()
    print(prepare(a.release, a.receipt))
