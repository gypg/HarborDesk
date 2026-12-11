"""Build, verify, or deterministically rebuild the offline .18/.19 field kit."""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSIONS = (18, 19)
GUIDE_NAME = "使用说明.md"
CHECKER_NAME = "tools/night9-field-check.ps1"
PACKAGER_NAME = "tools/package_night9_field_kit.py"
MANIFEST_NAME = "field-kit-manifest.json"
SUMS_NAME = "SHA256SUMS.txt"
FIXED_ZIP_TIME = (2020, 1, 1, 0, 0, 0)
SHA_RE = re.compile(r"^[0-9a-f]{64}$")
COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
REQUIRED_CASES = {
    18: {"bookmarks", "calendar", "edge_search", "frames", "geometry", "recovery", "resources", "routes", "series", "visual"},
    19: {"bookmarks", "calendar", "edge_search", "forced_window_search", "frames", "geometry", "recovery", "resources", "routes", "series", "startup", "visual"},
}


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def json_bytes(value: object) -> bytes:
    return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def safe_zip_name(name: str) -> bool:
    if not name or "\\" in name or "\x00" in name or name.startswith("/"):
        return False
    if any(ord(char) < 0x20 or char in '<>:"|?*' for char in name):
        return False
    parts = name.split("/")
    if any(part in ("", ".", "..") for part in parts):
        return False
    devices = {"CON", "PRN", "AUX", "NUL", "CLOCK$"}
    for part in parts:
        if part[-1] in ". ":
            return False
        stem = part.split(".", 1)[0].rstrip(" .").upper()
        if stem in devices or re.fullmatch(r"(?:COM|LPT)[0-9¹²³]", stem):
            return False
    return True


def zip_files(data: bytes, label: str) -> dict[str, bytes]:
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            bad = archive.testzip()
            if bad:
                raise ValueError(f"{label}: ZIP CRC failed at {bad}")
            files: dict[str, bytes] = {}
            folded_names: set[str] = set()
            kinds: dict[str, str] = {}
            for info in archive.infolist():
                name = info.filename
                directory = name.endswith("/")
                path = name[:-1] if directory else name
                if not safe_zip_name(path):
                    raise ValueError(f"{label}: unsafe ZIP path {name!r}")
                mode = (info.external_attr >> 16) & 0o170000
                if mode not in (0, 0o100000, 0o040000) or (directory and mode == 0o100000):
                    raise ValueError(f"{label}: non-regular ZIP entry {name}")
                if directory:
                    if info.file_size:
                        raise ValueError(f"{label}: non-empty directory entry {name}")
                    entry_kind = "dir"
                else:
                    if mode == 0o040000:
                        raise ValueError(f"{label}: file entry has directory mode {name}")
                    entry_kind = "file"
                folded = path.casefold()
                if folded in folded_names:
                    raise ValueError(f"{label}: duplicate or case-aliased ZIP path {name}")
                folded_names.add(folded)
                parts = path.split("/")
                for index in range(1, len(parts) + 1):
                    ancestor = "/".join(parts[:index]).casefold()
                    kind = entry_kind if index == len(parts) else "dir"
                    previous = kinds.get(ancestor)
                    if previous is not None and previous != kind:
                        raise ValueError(f"{label}: ZIP file/directory path collision {name}")
                    kinds[ancestor] = kind
                if directory:
                    continue
                files[path] = archive.read(info)
            return files
    except zipfile.BadZipFile as error:
        raise ValueError(f"{label}: invalid ZIP") from error


def require_sha(value: object, label: str) -> str:
    if not isinstance(value, str) or not SHA_RE.fullmatch(value.lower()):
        raise ValueError(f"{label}: expected a 64-digit SHA-256")
    return value.lower()


def canonical_receipt(raw: object, version: int) -> dict:
    if not isinstance(raw, dict):
        raise ValueError(f"preview.{version} receipt must be a JSON object")
    if raw.get("actual_extraction") is not True:
        raise ValueError(f"preview.{version} receipt does not attest an actual extraction")
    product = raw.get("product_commit")
    verify = raw.get("verification_commit")
    if not isinstance(product, str) or not COMMIT_RE.fullmatch(product):
        raise ValueError(f"preview.{version} receipt has an invalid product commit")
    if not isinstance(verify, str) or not COMMIT_RE.fullmatch(verify):
        raise ValueError(f"preview.{version} receipt has an invalid verification commit")
    cases = raw.get("passed_cases")
    if not isinstance(cases, list) or not cases or any(not isinstance(item, str) for item in cases):
        raise ValueError(f"preview.{version} receipt has no passed-case list")
    archive_hashes = raw.get("archives")
    expected_names = {
        f"HarborDock-0.6.0-preview.{version}-source-candidate.zip",
        f"HarborDock-0.6.0-preview.{version}-windows-x64-candidate.zip",
    }
    if not isinstance(archive_hashes, dict) or set(archive_hashes) != expected_names:
        raise ValueError(f"preview.{version} receipt archive names do not match the candidate")
    if not REQUIRED_CASES[version].issubset(cases):
        missing = ", ".join(sorted(REQUIRED_CASES[version] - set(cases)))
        raise ValueError(f"preview.{version} receipt misses required field cases: {missing}")
    return {
        "version": f"0.6.0-preview.{version}",
        "verification_commit": verify,
        "product_commit": product,
        "exe_sha256": require_sha(raw.get("exe_sha256"), "receipt EXE hash"),
        "source_zip_sha256": require_sha(
            archive_hashes[f"HarborDock-0.6.0-preview.{version}-source-candidate.zip"],
            "receipt source ZIP hash",
        ),
        "portable_zip_sha256": require_sha(
            archive_hashes[f"HarborDock-0.6.0-preview.{version}-windows-x64-candidate.zip"],
            "receipt portable ZIP hash",
        ),
        "tested_previous_sha256": require_sha(
            raw.get("tested_previous_sha256"), "receipt previous EXE hash"
        ),
        "actual_extraction": True,
        "passed_cases": list(cases),
    }


def read_receipt(path: Path, version: int) -> tuple[dict, bytes]:
    raw_bytes = path.read_bytes()
    return canonical_receipt(json.loads(raw_bytes.decode("utf-8-sig")), version), raw_bytes


def checksum_file(data: bytes, name: str) -> str:
    return f"{sha(data)}  {name}"


def check_release_sums(root: Path, version: int) -> dict[str, bytes]:
    names = {
        f"HarborDock-0.6.0-preview.{version}-source-candidate.zip",
        f"HarborDock-0.6.0-preview.{version}-windows-x64-candidate.zip",
    }
    sums_path = root / "SHA256SUMS.txt"
    rows: dict[str, str] = {}
    for line in sums_path.read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64})  ([^\r\n]+)", line)
        if not match:
            raise ValueError(f"preview.{version} SHA256SUMS.txt has an invalid row")
        name = match.group(2)
        if name in rows:
            raise ValueError(f"preview.{version} SHA256SUMS.txt repeats {name}")
        rows[name] = match.group(1).lower()
    if set(rows) != names:
        raise ValueError(f"preview.{version} SHA256SUMS.txt does not list exactly the two release ZIPs")
    result = {}
    for name in sorted(names):
        path = root / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"missing regular release artifact: {path}")
        data = path.read_bytes()
        if sha(data) != rows[name]:
            raise ValueError(f"preview.{version} release SHA mismatch: {name}")
        result[name] = data
    return result


def proof_from_archives(version: int, source_zip: bytes, portable_zip: bytes, receipt: dict) -> dict:
    version_text = f"0.6.0-preview.{version}"
    prefix = f"HarborDesk-{version_text}/"
    source = zip_files(source_zip, f"preview.{version} source ZIP")
    portable = zip_files(portable_zip, f"preview.{version} portable ZIP")
    try:
        with zipfile.ZipFile(io.BytesIO(source_zip)) as archive:
            source_comment = archive.comment.decode("ascii")
        with zipfile.ZipFile(io.BytesIO(portable_zip)) as archive:
            portable_comment = archive.comment.decode("ascii")
    except UnicodeDecodeError as error:
        raise ValueError(f"preview.{version} archive commit comment is not ASCII") from error
    if source_comment != receipt["verification_commit"] or portable_comment != source_comment:
        raise ValueError(f"preview.{version} archive commit comments disagree with the receipt")
    if not source or any(not name.startswith(prefix) for name in source):
        raise ValueError(f"preview.{version} source ZIP has an unexpected archive root")

    manifest_path = prefix + "crates/dock-preview/Cargo.toml"
    proof_path = prefix + "docs/verification.json"
    if manifest_path not in source or proof_path not in source or "docs/verification.json" not in portable:
        raise ValueError(f"preview.{version} source or portable ZIP lacks version proof")
    cargo = tomllib.loads(source[manifest_path].decode("utf-8"))
    manifest_version = cargo.get("package", {}).get("version")
    source_proof = json.loads(source[proof_path])
    portable_proof = json.loads(portable["docs/verification.json"])
    if source_proof != portable_proof:
        raise ValueError(f"preview.{version} source and portable verification records differ")
    if manifest_version != version_text or source_proof.get("version") != f"HarborDesk Dock {version_text}":
        raise ValueError(f"preview.{version} Cargo and verification versions do not match")
    if source_proof.get("distribution") != "candidate":
        raise ValueError(f"preview.{version} verification record is not a candidate")
    product_commit = source_proof.get("product_source_commit")
    if not isinstance(product_commit, str) or not COMMIT_RE.fullmatch(product_commit):
        raise ValueError(f"preview.{version} verification record has an invalid product commit")
    if product_commit != receipt["product_commit"]:
        raise ValueError(f"preview.{version} source commit does not match the receipt")
    proof_exe = require_sha(source_proof.get("binary_sha256"), f"preview.{version} verification EXE hash")
    source_archive_sha256 = require_sha(
        source_proof.get("source_archive_sha256"),
        f"preview.{version} verification source archive hash",
    )
    if proof_exe != receipt["exe_sha256"]:
        raise ValueError(f"preview.{version} verification EXE hash does not match the receipt")
    if "HarborDock.exe" not in portable or sha(portable["HarborDock.exe"]) != receipt["exe_sha256"]:
        raise ValueError(f"preview.{version} portable ZIP EXE hash does not match the receipt")
    return {
        "source_files": source,
        "portable_files": portable,
        "version": version_text,
        "verification_commit": source_comment,
        "product_commit": receipt["product_commit"],
        "exe_sha256": receipt["exe_sha256"],
        "source_zip_sha256": sha(source_zip),
        "portable_zip_sha256": sha(portable_zip),
        "source_archive_sha256": source_archive_sha256,
        "tested_previous_sha256": receipt["tested_previous_sha256"],
        "passed_cases": receipt["passed_cases"],
    }


def extract_license_entries(version: int, portable_files: dict[str, bytes]) -> dict[str, bytes]:
    required = {
        "LICENSE",
        "NOTICE.md",
        "desktop/lume/LICENSE",
        "desktop/lume/SOURCE-REVISION.txt",
        "desktop/lume/THIRD-PARTY.md",
    }
    selected = {
        name: data
        for name, data in portable_files.items()
        if name in required or name.startswith("licenses/")
    }
    if not required.issubset(selected) or "licenses/cargo/INDEX.md" not in selected:
        raise ValueError(f"preview.{version} portable ZIP lacks required license material")
    return {f"licenses/preview{version}/{name}": data for name, data in selected.items()}


def make_checklist(proofs: list[dict], script_present: bool) -> bytes:
    lines = [
        "# P7 夜间包验收清单",
        "",
        "## 本地封装校验",
        "",
        "- [x] 两版便携 ZIP、源码 ZIP 与对应 receipt 的 SHA-256 一致。",
        "- [x] 源码 Cargo 版本、验证记录、ZIP 注释提交号与实际解压 EXE 关联一致。",
        "- [x] `.19` 解压复测记录中的上一版 EXE 哈希等于 `.18` EXE 哈希。",
        "- [x] ZIP CRC 与重建包读回文件清单、内容和哈希已检查。",
        f"- [{'x' if script_present else ' '}] `tools/night9-field-check.ps1`" + ("已随包提供。" if script_present else "构包时尚未到位；其余内容可离线验收。"),
        "",
        "## 发行验收记录",
        "",
    ]
    for proof in proofs:
        lines += [
            f"### `{proof['version']}`",
            "",
            f"- 复测 receipt：实际解压已确认；通过用例数 **{len(proof['passed_cases'])}**。",
            f"- EXE SHA-256：`{proof['exe_sha256']}`。",
            f"- 产品源码提交：`{proof['product_commit']}`；验证提交：`{proof['verification_commit']}`。",
            "",
        ]
    lines += [
        "## 手工设备项",
        "",
        "- Windows 11 手工现场验收：**未验**。",
        "- 物理设备（多屏、混合 DPI、高刷新率、真实睡眠等）验收：**未验**。",
        "- 两版开发机复测 receipt 记录的宿主为 Windows 10 build 19045 x64；离线脚本结果不替代以上设备实测。",
        "",
    ]
    return "\n".join(lines).encode("utf-8")


def make_manifest(
    proofs: list[dict], checker_sha256: str, packager_sha256: str, guide_sha256: str
) -> bytes:
    return json_bytes(
        {
            "schema_version": 1,
            "product": "HarborDesk",
            "kit": "night9-preview18-preview19-offline-field-kit",
            "distribution": "candidate",
            "pair": [proof["version"] for proof in proofs],
            "artifacts": [
                {
                    key: proof[key]
                    for key in (
                        "version",
                        "product_commit",
                        "verification_commit",
                        "exe_sha256",
                        "portable_zip_sha256",
                        "source_zip_sha256",
                        "source_archive_sha256",
                        "tested_previous_sha256",
                        "receipt_sha256",
                        "passed_cases",
                    )
                }
                for proof in proofs
            ],
            "field_check_script_included": True,
            "field_check_script_sha256": checker_sha256,
            "packager_sha256": packager_sha256,
            "guide_sha256": guide_sha256,
            "manual_windows_11_tested": False,
            "physical_device_tested": False,
            "rebuildable": True,
        }
    )


def make_sums(files: dict[str, bytes]) -> bytes:
    # SHA values are ASCII; package paths may include the guide's Chinese name.
    return ("\n".join(checksum_file(files[name], name) for name in sorted(files)) + "\n").encode("utf-8", errors="strict")


def zip_info(name: str) -> zipfile.ZipInfo:
    info = zipfile.ZipInfo(name, FIXED_ZIP_TIME)
    info.create_system = 3
    info.compress_type = zipfile.ZIP_STORED
    info.external_attr = 0o100644 << 16
    info.flag_bits |= 0x800 if not name.isascii() else 0
    return info


def write_deterministic_zip(path: Path, files: dict[str, bytes]) -> None:
    with zipfile.ZipFile(path, "x", compression=zipfile.ZIP_STORED) as archive:
        for name in sorted(files):
            if not safe_zip_name(name):
                raise ValueError(f"unsafe output path: {name}")
            archive.writestr(zip_info(name), files[name])


def publish_new_zip(output: Path, files: dict[str, bytes]) -> str:
    output = output.absolute()
    if not output.parent.is_dir():
        raise ValueError("output parent directory must already exist")
    if output.exists():
        raise FileExistsError(output)
    with tempfile.TemporaryDirectory(prefix=".night9-field-kit-", dir=output.parent) as temp:
        staged = Path(temp) / output.name
        write_deterministic_zip(staged, files)
        verify_kit(staged)
        try:
            os.rename(staged, output)
        except FileExistsError:
            raise FileExistsError(output) from None
    return sha(output.read_bytes())


def ensure_new_output(output: Path, forbidden_roots: list[Path]) -> Path:
    destination = output.absolute()
    if any(destination == root or root in destination.parents for root in forbidden_roots):
        raise ValueError("output ZIP must be outside both sealed release directories")
    return destination


def build_files(old_dir: Path, old_receipt_path: Path, new_dir: Path, new_receipt_path: Path) -> dict[str, bytes]:
    roots = [old_dir.resolve(strict=True), new_dir.resolve(strict=True)]
    if roots[0] == roots[1]:
        raise ValueError("preview.18 and preview.19 must come from distinct release directories")
    receipt_inputs = [
        read_receipt(old_receipt_path, 18),
        read_receipt(new_receipt_path, 19),
    ]
    receipts = [item[0] for item in receipt_inputs]
    releases = [check_release_sums(root, version) for root, version in zip(roots, VERSIONS, strict=True)]

    proofs = []
    files: dict[str, bytes] = {}
    for version, release, receipt, (_, original_receipt) in zip(
        VERSIONS, releases, receipts, receipt_inputs, strict=True
    ):
        source_name = f"HarborDock-0.6.0-preview.{version}-source-candidate.zip"
        portable_name = f"HarborDock-0.6.0-preview.{version}-windows-x64-candidate.zip"
        source_zip, portable_zip = release[source_name], release[portable_name]
        if sha(source_zip) != receipt["source_zip_sha256"] or sha(portable_zip) != receipt["portable_zip_sha256"]:
            raise ValueError(f"preview.{version} release ZIP hashes disagree with its extraction receipt")
        proof = proof_from_archives(version, source_zip, portable_zip, receipt)
        extracted = roots[version - 18] / "portable"
        exe_path = extracted / "HarborDock.exe"
        proof_path = extracted / "docs" / "verification.json"
        if not exe_path.is_file() or not proof_path.is_file():
            raise ValueError(f"preview.{version} release directory lacks the extracted portable receipt files")
        if sha(exe_path.read_bytes()) != receipt["exe_sha256"]:
            raise ValueError(f"preview.{version} extracted EXE hash disagrees with the receipt")
        extracted_proof = json.loads(proof_path.read_bytes())
        archived_proof = json.loads(proof["portable_files"]["docs/verification.json"])
        if extracted_proof != archived_proof:
            raise ValueError(f"preview.{version} extracted verification record differs from portable ZIP")
        files[f"packages/{portable_name}"] = portable_zip
        files[f"packages/{source_name}"] = source_zip
        files.update(extract_license_entries(version, proof["portable_files"]))
        receipt_path = f"receipts/preview{version}-extraction-retest.json"
        files[receipt_path] = original_receipt
        proof["receipt_path"] = receipt_path
        proof["receipt_sha256"] = sha(original_receipt)
        proofs.append(proof)

    if proofs[1]["tested_previous_sha256"] != proofs[0]["exe_sha256"]:
        raise ValueError("preview.19 extraction receipt does not point to the accepted preview.18 EXE")

    files[GUIDE_NAME] = (ROOT / "docs" / "field-kit-19.md").read_bytes()
    packager_path = ROOT / "tools" / "package_night9_field_kit.py"
    files[PACKAGER_NAME] = packager_path.read_bytes()
    checker = ROOT / CHECKER_NAME
    if checker.is_symlink() or not checker.is_file() or checker.stat().st_size == 0 or checker.stat().st_size > 2 * 1024 * 1024:
        raise ValueError("night9-field-check.ps1 is required and must be a non-empty regular file no larger than 2 MiB")
    files[CHECKER_NAME] = checker.read_bytes()
    files["验收清单.md"] = make_checklist(proofs, True)
    files[MANIFEST_NAME] = make_manifest(
        proofs,
        sha(files[CHECKER_NAME]),
        sha(files[PACKAGER_NAME]),
        sha(files[GUIDE_NAME]),
    )
    files[SUMS_NAME] = make_sums(files)
    return files


def receipt_from_kit(data: bytes, version: int) -> dict:
    return canonical_receipt(json.loads(data), version)


def verify_kit(path: Path) -> dict:
    data = path.read_bytes()
    entries = zip_files(data, "field kit")
    expected_files = {
        GUIDE_NAME,
        "验收清单.md",
        PACKAGER_NAME,
        CHECKER_NAME,
        MANIFEST_NAME,
        SUMS_NAME,
        *(f"packages/HarborDock-0.6.0-preview.{version}-{kind}-candidate.zip" for version in VERSIONS for kind in ("source", "windows-x64")),
        *(f"receipts/preview{version}-extraction-retest.json" for version in VERSIONS),
    }
    missing_required = sorted(expected_files - entries.keys())
    if missing_required:
        raise ValueError(f"field kit missing required members: {missing_required}")
    if SUMS_NAME not in entries or MANIFEST_NAME not in entries or GUIDE_NAME not in entries:
        raise ValueError("field kit lacks its checksum index, manifest, or user guide")
    lines = entries[SUMS_NAME].decode("utf-8", errors="strict").splitlines()
    sums = {}
    for line in lines:
        match = re.fullmatch(r"([0-9a-f]{64})  (.+)", line)
        if not match or match.group(2) in sums:
            raise ValueError("field kit SHA256SUMS.txt has an invalid or duplicate row")
        sums[match.group(2)] = match.group(1)
    expected_names = set(entries) - {SUMS_NAME}
    if set(sums) != expected_names:
        raise ValueError("field kit checksum index does not cover its file list")
    for name in sorted(expected_names):
        if sha(entries[name]) != sums[name]:
            raise ValueError(f"field kit checksum mismatch: {name}")

    manifest = json.loads(entries[MANIFEST_NAME])
    if manifest.get("schema_version") != 1 or manifest.get("pair") != ["0.6.0-preview.18", "0.6.0-preview.19"]:
        raise ValueError("field kit manifest has an unexpected version pair")
    script_present = CHECKER_NAME in entries
    if not script_present:
        raise ValueError("field kit must include tools/night9-field-check.ps1")
    if not entries[CHECKER_NAME] or len(entries[CHECKER_NAME]) > 2 * 1024 * 1024:
        raise ValueError("field check script must be non-empty and no larger than 2 MiB")
    if manifest.get("field_check_script_included") is not True:
        raise ValueError("field kit manifest must attest the included field check script")
    if manifest.get("manual_windows_11_tested") is not False or manifest.get("physical_device_tested") is not False:
        raise ValueError("field kit must state that manual Win11 and physical device checks are pending")

    proofs = []
    receipts = []
    for version in VERSIONS:
        receipt_name = f"receipts/preview{version}-extraction-retest.json"
        receipt = receipt_from_kit(entries[receipt_name], version)
        receipt["receipt_sha256"] = sha(entries[receipt_name])
        receipts.append(receipt)
        source_name = f"packages/HarborDock-0.6.0-preview.{version}-source-candidate.zip"
        portable_name = f"packages/HarborDock-0.6.0-preview.{version}-windows-x64-candidate.zip"
        source_zip, portable_zip = entries[source_name], entries[portable_name]
        if sha(source_zip) != receipt["source_zip_sha256"] or sha(portable_zip) != receipt["portable_zip_sha256"]:
            raise ValueError(f"preview.{version} package bytes differ from the receipt")
        proof = proof_from_archives(version, source_zip, portable_zip, receipt)
        proof["receipt_sha256"] = receipt["receipt_sha256"]
        for name, content in extract_license_entries(version, proof["portable_files"]).items():
            if entries.get(name) != content:
                raise ValueError(f"field kit license copy differs from portable payload: {name}")
        proofs.append(proof)
    if proofs[1]["tested_previous_sha256"] != proofs[0]["exe_sha256"]:
        raise ValueError("field kit .19-to-.18 EXE hash linkage failed")
    for version, proof in zip(VERSIONS, proofs, strict=True):
        expected_files.update(extract_license_entries(version, proof["portable_files"]))
    if set(entries) != expected_files:
        missing = sorted(expected_files - set(entries))
        extra = sorted(set(entries) - expected_files)
        raise ValueError(f"field kit member list mismatch (missing={missing}, extra={extra})")
    expected_manifest = json.loads(
        make_manifest(
            proofs,
            sha(entries[CHECKER_NAME]),
            sha(entries[PACKAGER_NAME]),
            sha(entries[GUIDE_NAME]),
        )
    )
    if manifest != expected_manifest:
        raise ValueError("field kit manifest does not match its receipts and nested package proofs")
    checklist = entries["验收清单.md"].decode("utf-8")
    guide = entries[GUIDE_NAME].decode("utf-8")
    for required_text in ("Windows 11 手工现场验收：**未验**", "物理设备", "现场验收"):
        if required_text not in checklist + "\n" + guide:
            raise ValueError("field kit must explicitly mark Windows 11 and physical-device testing as untested")
    return {
        "files": len(entries),
        "bytes": len(data),
        "zip_sha256": sha(data),
        "exe_sha256": {proof["version"]: proof["exe_sha256"] for proof in proofs},
        "field_check_script_included": script_present,
    }


def rebuild_from_kit(source: Path, output: Path) -> dict:
    verified = verify_kit(source)
    files = zip_files(source.read_bytes(), "source field kit")
    digest = publish_new_zip(output, files)
    return {**verified, "rebuilt_sha256": digest, "output": str(output)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    build = subparsers.add_parser("build", help="assemble a new kit from the two accepted release directories and extraction receipts")
    build.add_argument("preview18_dir", type=Path)
    build.add_argument("preview18_receipt", type=Path)
    build.add_argument("preview19_dir", type=Path)
    build.add_argument("preview19_receipt", type=Path)
    build.add_argument("output_zip", type=Path)
    verify = subparsers.add_parser("verify", help="verify an existing field kit offline")
    verify.add_argument("kit_zip", type=Path)
    rebuild = subparsers.add_parser("rebuild", help="rebuild a byte-identical kit from its packaged inputs")
    rebuild.add_argument("kit_zip", type=Path)
    rebuild.add_argument("output_zip", type=Path)
    args = parser.parse_args()
    try:
        if args.command == "build":
            output = ensure_new_output(
                args.output_zip,
                [args.preview18_dir.resolve(strict=True), args.preview19_dir.resolve(strict=True)],
            )
            files = build_files(args.preview18_dir, args.preview18_receipt, args.preview19_dir, args.preview19_receipt)
            digest = publish_new_zip(output, files)
            result = verify_kit(output)
            print(json.dumps({**result, "output": str(output), "sha256": digest}, ensure_ascii=False, sort_keys=True))
        elif args.command == "verify":
            print(json.dumps(verify_kit(args.kit_zip), ensure_ascii=False, sort_keys=True))
        else:
            print(json.dumps(rebuild_from_kit(args.kit_zip, args.output_zip), ensure_ascii=False, sort_keys=True))
    except (OSError, KeyError, UnicodeError, json.JSONDecodeError, tomllib.TOMLDecodeError, zipfile.BadZipFile, ValueError) as error:
        parser.exit(2, f"field-kit error: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
