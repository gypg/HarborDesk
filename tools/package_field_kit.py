"""Assemble the two unmodified, paired releases and the offline field checks for a clean PC."""

import argparse
import hashlib
import json
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCES = {
    "0.6.0-preview.6": (
        "public",
        "466bd6d45edc8999bdf46be7960bdb1536c9b0fe704541e39bf72615e062aee7",
    ),
    "0.6.0-preview.8": (
        "candidate",
        "491526ce1f5fd8c72e8e82a3b2f91f445e84a7a26c8f7de5e21a9e07bb7e846b",
    ),
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def build(old_dir, new_dir, out):
    if out.exists() or not out.parent.is_dir():
        raise ValueError("Choose a new ZIP in an existing directory")
    files = {
        name: (ROOT / path).read_bytes().replace(b"\r\n", b"\n")
        for name, path in {
            "LICENSE": "LICENSE",
            "NOTICE.md": "NOTICE.md",
            "开始使用.md": "docs/field-kit.md",
            "portable-field-check.ps1": "tools/portable-field-check.ps1",
            "verify-portable.ps1": "tools/verify-portable.ps1",
            "upgrade-record.json": "docs/upgrade-record.json",
        }.items()
    }
    proof = json.loads(files["upgrade-record.json"])
    packages = proof["packages"]
    if (
        [p["version"] for p in packages] != list(SOURCES)
        or proof["normal_dock_processes"] != 5
        or [s["stage"] for s in proof["stages"]]
        != ["seed-.6", "upgrade-.8", "restart-.8", "rollback-.6", "return-.8"]
        or proof["rollback_clock"]
        != {"same_bytes": True, "same_file_id": True, "same_last_write_time": True}
    ):
        raise ValueError("Cross-version verification record does not cover this pair")
    for record, folder in zip(packages, (old_dir, new_dir), strict=True):
        version = record["version"]
        channel, source_digest = SOURCES[version]
        for kind, expected in [
            ("source", source_digest),
            ("windows-x64", record["zip_sha256"]),
        ]:
            name = f"HarborDock-{version}-{kind}-{channel}.zip"
            data = (folder / name).read_bytes()
            if sha(data) != expected:
                raise ValueError(f"SHA-256 mismatch: {name}")
            files["packages/" + name] = data
    sums = "".join(f"{sha(data)}  {name}\n" for name, data in sorted(files.items()))
    files["SHA256SUMS.txt"] = sums.encode("utf-8")
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        staged = Path(temp) / "kit.zip"
        with zipfile.ZipFile(staged, "x") as z:
            for name, data in sorted(files.items()):
                # Fixed timestamp; the four input ZIPs retain their original bytes.
                info = zipfile.ZipInfo(name)
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                method = (
                    zipfile.ZIP_STORED
                    if name.endswith(".zip")
                    else zipfile.ZIP_DEFLATED
                )
                z.writestr(info, data, compress_type=method)
        with zipfile.ZipFile(staged) as z:
            if (
                z.testzip()
                or set(z.namelist()) != set(files)
                or any(z.read(n) != b for n, b in files.items())
            ):
                raise ValueError("Field kit read-back did not match its inputs")
        staged.rename(out)
    return sha(out.read_bytes())


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("public_6_dir", type=Path)
    p.add_argument("candidate_8_dir", type=Path)
    p.add_argument("new_kit_zip", type=Path)
    args = p.parse_args()
    print(
        f"{build(args.public_6_dir, args.candidate_8_dir, args.new_kit_zip)}  {args.new_kit_zip.name}"
    )
