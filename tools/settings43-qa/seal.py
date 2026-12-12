"""Read back S38/worker diffs and seal source-bound QA receipts, never build."""
from __future__ import annotations
import hashlib
import json
import os
from pathlib import Path
import tomllib
from datetime import datetime, timezone
from run_qa import QA, ROOT, source_hashes

BASE=Path(r"F:\project\codex\rust桌面美化\GitHub\qa-next\resume-ci34-24cdbac3\product38-1\source")
PRODUCT_PREFIXES=("crates/settings-panel/", "crates/app-preferences/")
QA_PREFIX="tools/settings43-qa/"

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def inventory(root):
    files={}
    for directory, folders, names in os.walk(root, followlinks=False):
        folders[:]=[n for n in folders if n not in (".git", "target", "__pycache__")]
        for name in names:
            path=Path(directory)/name
            files[path.relative_to(root).as_posix()]=path
    return files

def permitted(path):
    return path in ("Cargo.toml", "Cargo.lock") or path.startswith(PRODUCT_PREFIXES+(QA_PREFIX,))

def atomic_json(path,value):
    temporary=path.with_name(path.name+".tmp")
    temporary.write_text(json.dumps(value,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    temporary.replace(path)

def check_root_delta():
    b=tomllib.loads((BASE/"Cargo.toml").read_text(encoding="utf-8-sig"))
    n=tomllib.loads((ROOT/"Cargo.toml").read_text(encoding="utf-8-sig"))
    members=n["workspace"]["members"]
    assert members.count("crates/app-preferences")==1
    members.remove("crates/app-preferences")
    assert b==n,"root Cargo.toml delta beyond new member"
    b=tomllib.loads((BASE/"Cargo.lock").read_text(encoding="utf-8-sig"))
    n=tomllib.loads((ROOT/"Cargo.lock").read_text(encoding="utf-8-sig"))
    new=[p for p in n["package"] if p["name"]=="harbor-app-preferences"]
    assert len(new)==1 and new[0]["dependencies"]==["serde","serde_json","windows-sys"]
    n["package"].remove(new[0])
    panel=next(p for p in n["package"] if p["name"]=="harbor-settings-panel")
    assert panel["dependencies"].count("harbor-app-preferences")==1
    panel["dependencies"].remove("harbor-app-preferences")
    assert b==n,"lockfile delta beyond shared crate and settings dependency"

def main():
    check_root_delta()
    baseline=inventory(BASE)
    current=inventory(ROOT)
    changes=[]
    for relative in sorted(baseline.keys()|current.keys()):
        b=baseline.get(relative)
        n=current.get(relative)
        bh=digest(b) if b else None
        nh=digest(n) if n else None
        if bh!=nh:
            if not permitted(relative):
                raise RuntimeError(f"out of whitelist: {relative}")
            if not n:
                raise RuntimeError(f"unexpected deletion: {relative}")
            changes.append(dict(path=relative,base_path=str(b) if b else None,new_path=str(n),base_sha256=bh,new_sha256=nh,bytes=n.stat().st_size))
    source_files=[v for v in changes if not v["path"].startswith(QA_PREFIX)]
    qa_sources=[v for v in changes if v["path"].startswith(QA_PREFIX) and (v["path"].endswith(".py") or v["path"]==QA_PREFIX+"README.md")]
    current_hashes=source_hashes()
    receipts={}
    for phase in ("preferences", "panel", "build", "native"):
        path=QA/f"{phase}.json"
        receipt=json.loads(path.read_text(encoding="utf-8"))
        assert receipt["status"]=="PASS" and receipt["exit_code"]==0 and receipt["natural_exit"] and not receipt["forced_cleanup"]
        assert receipt["source_hashes"]==current_hashes and receipt["source_unchanged"],f"{phase} source does not match final bytes"
        assert receipt["job_active_before_close"]==0 and receipt["job_closed"]
        assert receipt["log_sha256"]==digest(QA/f"{phase}.log")
        if phase in ("preferences","panel"):
            assert receipt["tests"]["passed"]>0 and receipt["tests"]["failed"]==0
        receipts[phase]=dict(path=str(path),sha256=digest(path),log_path=str(QA/f"{phase}.log"),log_sha256=receipt["log_sha256"],exit_code=0,tests=receipt["tests"],native_cases_passed=receipt["native_cases_passed"],natural_exit=True,forced_cleanup=False,job_active_before_close=0,job_closed=True,elapsed_seconds=receipt["elapsed_seconds"])
    native=(QA/"native.log").read_text(encoding="utf-8")
    for required in ('"temporary_hkcu":true','"neighbor_preserved":true','"real_run_written":false','"private_desktop_closed":true','"original_thread_desktop_restored":true','"foreground_unchanged":true','"temporary_profile_removed":true'):
        assert required in native,required
    py=json.loads((QA/"python-tests.json").read_text(encoding="utf-8"))
    assert py["exit_code"]==0 and py["passed"]>0
    assert py["source_hashes"]=={v["path"]:v["new_sha256"] for v in qa_sources if v["path"].endswith(".py") and not v["path"].endswith("seal.py")}
    assert py["log_sha256"]==digest(QA/"python-tests.log")
    manifest=dict(batch="settings43",base=str(BASE),source=str(ROOT),base_file_count=len(baseline),product_changed_count=len(source_files),qa_source_count=len(qa_sources),root_delta="new app-preferences crate and settings dependency only",out_of_whitelist=[],deleted=[],files=source_files+qa_sources,source_hashes=current_hashes)
    atomic_json(QA/"source-hashes43.json",manifest)
    mh=digest(QA/"source-hashes43.json")
    (QA/"manifest.sha256").write_text(mh+"  source-hashes43.json\n",encoding="ascii")
    verified=dict(batch="settings43",generated_at=datetime.now(timezone.utc).isoformat(),status="PASS",manifest_sha256=mh,source_hashes=current_hashes,product_files=[v["path"] for v in source_files],qa_sources=[v["path"] for v in qa_sources],rust_all_targets_passed=sum(receipts[p]["tests"]["passed"] for p in ("preferences","panel")),rust_all_targets_ignored=receipts["panel"]["tests"]["ignored"],doc_tests_counted=False,receipts=receipts,python_tests=py,real_run_written_by_qa=False,actual_consumers=["settings.language","settings.uiTheme","settings.interfaceScale","startup.explicit_ui_save"],pending_module_consumers=["balancedMode","gameMode","autoGameMode","gamePrograms","dataDirectory","wallpaperDirectory","updateReminders"],goal_p5_exit_closed=False)
    atomic_json(QA/"verified43.json",verified)
    print(json.dumps({k:v for k,v in verified.items() if k not in ("source_hashes", "receipts","python_tests")},ensure_ascii=False,indent=2))

if __name__=="__main__":
    main()
