"""Create reviewable account44 source, evidence and binary bundles from actual files."""
import difflib, hashlib, json, os, pathlib, struct, zipfile
import run

QA, ROOT, OUT = run.QA, run.ROOT, run.OUT
WORKSPACE = ROOT.parents[3]

def bundle(path, entries):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for entry, name in entries:
            z.write(entry, name)
    with zipfile.ZipFile(path) as z:
        assert z.testzip() is None
    return {"path": str(path.relative_to(ROOT)), "sha256": run.sha(path), "bytes": path.stat().st_size}

def main():
    audit = run.whitelist_audit()
    results = json.loads((OUT / "results.json").read_text(encoding="utf-8"))
    assert results["passed"]
    assert all(r["passed"] and r["natural_exit"] and not r["forced_termination"] for r in results["native_external_close"].values())
    lume = WORKSPACE / "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild"
    glass = WORKSPACE / "02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard"
    refs = []
    for directory in (lume / "core/account", lume / "platform/windows/account"):
        refs.extend(p for p in directory.glob("*") if p.is_file())
    refs.extend(lume / p for p in ("apps/shell/account_session.cpp", "apps/shell/account_session.h",
                                 "core/ui/account_page_protocol.cpp", "core/ui/account_page_protocol.h"))
    refs.extend(glass / p for p in ("Store.cs", "WeatherClient.cs", "OnlineUpdate.cs", "Controller.cs", "WallpaperSettingsUi.cs"))
    refs.append(WORKSPACE / "03-桌面美化工程（Win10开发交接包）/HarborDesk-Dev/HarborDesk/docs/port/parity-catalog.md")
    run.write(QA / "reference-hashes.json", {"reference_files": [
        {"path": str(p.relative_to(WORKSPACE)), "sha256": run.sha(p), "bytes": p.stat().st_size} for p in sorted(refs)]})
    baseline = json.loads((QA / "baseline.json").read_text(encoding="utf-8"))["files"]
    patch = []
    for name in ("Cargo.toml", "Cargo.lock"):
        before = (run.FROZEN / name).read_text(encoding="utf-8").splitlines(keepends=True)
        after = (ROOT / name).read_text(encoding="utf-8").splitlines(keepends=True)
        patch.extend(difflib.unified_diff(before, after, fromfile="a/" + name, tofile="b/" + name))
    patch_path = QA / "workspace.patch"
    patch_tmp = patch_path.with_suffix(".patch.tmp")
    patch_tmp.write_text("".join(patch), encoding="utf-8")
    os.replace(patch_tmp, patch_path)
    implementations = [ROOT / "Cargo.toml", ROOT / "Cargo.lock"]
    for crate in ("account-core", "account-panel"):
        implementations.extend(p for p in (ROOT / "crates" / crate).rglob("*") if p.is_file())
    sources = implementations + [p for p in QA.iterdir() if p.is_file() and p.suffix in {".py", ".rs", ".md", ".patch"}]
    sources += [QA / "qualification.json", QA / "reference-hashes.json", QA / "baseline.json"]
    sources = sorted(set(sources))
    rows = [{"path": p.relative_to(ROOT).as_posix(), "base_sha256": baseline.get(p.relative_to(ROOT).as_posix()),
             "new_sha256": run.sha(p), "bytes": p.stat().st_size} for p in sources]
    run.write(QA / "delivery-manifest.json", {"batch": "account44-20261212", "base": "frozen-S38",
              "added": sum(r["base_sha256"] is None for r in rows),
              "modified": sum(r["base_sha256"] is not None for r in rows), "audit": audit, "files": rows})
    binaries = [run.TARGET / "debug/account44-probe.exe", run.TARGET / "debug/harbor-account-panel.exe"]
    binary_rows = []
    for p in binaries:
        b = p.read_bytes()
        pe = struct.unpack_from("<I", b, 0x3c)[0]
        assert b[pe:pe+4] == b"PE\0\0"
        subsystem = struct.unpack_from("<H", b, pe+24+68)[0]
        if p.name == "harbor-account-panel.exe": assert subsystem == 2
        assert run.sha(p) == results["binaries"][p.name]["sha256"], "binary changed after QA"
        binary_rows.append({"path": str(p.relative_to(ROOT)), "sha256": run.sha(p), "bytes": len(b),
                            "pe_subsystem": subsystem})
    evidence = [p for p in QA.rglob("*") if p.is_file() and (
        p.suffix == ".log" or (p.parent == OUT and p.suffix == ".json")
        or p.name.endswith(("-ready.json", "-lifecycle.json")) or p.name in {"results.json", "whitelist-audit.json", "native-result.json", "native-entry.json"}
        or p.parent == QA / "artifacts/contracts")]
    run.write(QA / "evidence-hashes.json", {"binaries": binary_rows, "files": [
        {"path": p.relative_to(ROOT).as_posix(), "base_sha256": None, "new_sha256": run.sha(p), "sha256": run.sha(p), "bytes": p.stat().st_size} for p in sorted(evidence)]})
    hashes = [QA / "delivery-manifest.json", QA / "evidence-hashes.json"]
    packages = []
    packages.append(bundle(QA / "account44-source-whitelist.zip", [(p, p.relative_to(ROOT).as_posix()) for p in sources + hashes]))
    packages.append(bundle(QA / "account44-evidence.zip", [(p, p.relative_to(ROOT).as_posix()) for p in sorted(evidence) + hashes]))
    packages.append(bundle(QA / "account44-binaries.zip", [(p, p.name) for p in binaries]))
    run.write(QA / "handoff.json", {"batch": "account44-20261212", "status": "ready-for-mainline-review",
              "tests_passed": results["tests_passed"], "external_native_close_passed": len(results["native_external_close"]), "external_platform": "pending", "source_files": len(rows),
              "manifest_sha256": run.sha(QA / "delivery-manifest.json"),
              "evidence_hashes_sha256": run.sha(QA / "evidence-hashes.json"), "binaries": binary_rows, "packages": packages})
    print(json.dumps(json.loads((QA / "handoff.json").read_text(encoding="utf-8")), ensure_ascii=False, indent=2))

if __name__ == "__main__":
    main()
