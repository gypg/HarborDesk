"""校验此交付包内的全部已登记文件。"""
import hashlib
import json
from pathlib import Path


def main():
    root = Path(__file__).resolve().parent
    index = json.loads((root / "evidence-index.json").read_text("utf-8"))
    for item in index["files"]:
        path = (root / item["path"]).resolve()
        if not path.is_relative_to(root):
            raise ValueError(item["path"])
        data = path.read_bytes()
        if len(data) != item["bytes"] or hashlib.sha256(data).hexdigest() != item["sha256"]:
            raise ValueError(f"artifact hash mismatch: {item['path']}")
    print(json.dumps({"bundle": str(root), "verified_files": len(index["files"]), "passed": True}, ensure_ascii=False))


if __name__ == "__main__":
    main()
