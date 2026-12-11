"""Create a local download-only commit from the released field kit and its committed qualification."""

import argparse
import json
import re
import zipfile
from pathlib import Path

from candidate_download_tree import digest, git
from package_night9_field_kit import verify_kit

FILENAME = "HarborDock-preview19-field-kit-1.zip"
RECORD = "docs/validation/field-kit-19.json"


def prepare(kit, commit):
    if not re.fullmatch(r"[a-f0-9]{40}", commit):
        raise ValueError("pin the immutable source commit containing the qualification record")
    result = verify_kit(kit)
    proof_bytes = git("show", f"{commit}:{RECORD}")
    proof = json.loads(proof_bytes)
    hosts = proof["hosts"]
    data = kit.read_bytes()
    sha = digest(data)
    checker = git("show", f"{commit}:tools/night9-field-check.ps1")
    if not (proof["passed"] is True and proof["kit_sha256"] == result["zip_sha256"] == sha
            and len(data) == proof["kit_bytes"] and digest(checker) == proof["packaged_checker_sha256"]
            and proof["packaged_rebuild_byte_identical"] is True and proof["independent_build_byte_identical"] is True
            and proof["pair_extracted_unchanged"] is True and result["files"] == proof["zip_members"]
            and proof["rollback"]["from_19_to_18_and_back"] is True and proof["manual_devices"] == "NOT_TESTED"
            and set(hosts) == {"powershell", "pwsh"} and all(h["offline_checks_passed"] == 12 for h in hosts.values())):
        raise ValueError("kit bytes or test coverage differ from the committed evidence")
    with zipfile.ZipFile(kit) as z:
        for member, source in [("使用说明.md", "docs/field-kit-19.md"), ("tools/night9-field-check.ps1", "tools/night9-field-check.ps1"),
                               ("tools/package_night9_field_kit.py", "tools/package_night9_field_kit.py")]:
            if z.read(member) != git("show", f"{commit}:{source}"):
                raise ValueError(f"downloaded {member} would differ from its pinned source")
    files = {
        FILENAME: data,
        "SHA256SUMS.txt": f"{sha}  {FILENAME}\n".encode("ascii"),
        "qualification.json": proof_bytes,
        "LICENSE": git("show", f"{commit}:LICENSE"),
        "README.md": (f"# HarborDock · `.19` 与 `.18` 离线验收包\n\n[下载完整 ZIP]({FILENAME}) · "
                      "[SHA-256](SHA256SUMS.txt) · [Win10 实测记录](qualification.json)\n\n"
                      "解压整包后打开《使用说明》。包中含两版便携程序、对应源码、原始校验记录和现场检查脚本。"
                      "在新的用户配置中可以试用 `.19`、回到 `.18`，再返回 `.19`。\n\n"
                      "Win10 上使用 Windows PowerShell 5.1 和 PowerShell 7 实测。Win11 与物理设备项目请在目标机单独记录。\n").encode(),
    }
    rows = []
    for name, raw in sorted(files.items()):
        blob = git("hash-object", "-w", "--stdin", data=raw).decode().strip()
        rows.append(f"100644 blob {blob}\t{name}\n")
    tree = git("mktree", data="".join(rows).encode("ascii")).decode().strip()
    return git("commit-tree", tree, "-m", "Download the verified offline HarborDock .19/.18 field kit").decode().strip()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kit_zip", type=Path)
    parser.add_argument("qualification_commit")
    args = parser.parse_args()
    print(prepare(args.kit_zip, args.qualification_commit))
