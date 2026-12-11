"""Exercise the actual nested .19/.18 kit with both PowerShell hosts and a real rollback."""

import argparse
import concurrent.futures
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path, PurePosixPath

from package_night9_field_kit import verify_kit, zip_files

TOOLS = Path(__file__).resolve().parent
# Accepted ZIP bytes; do not execute an arbitrary self-consistent input kit.
ARCHIVES = {
    18: ("784b65f252ebd1cca9f7ed8ff1b2e7a0fc5f68c9ecb1e9bc712c103fa51db89f",
         "fa2caa49c4187290b996ee5eb3af726e7889cbc4c17b24cd8814f8d4f5c0fd90"),
    19: ("f53cc712f3bec5d1e2fc91efe19fedc2ef8da484e409067ed5be817f21db2ae4",
         "cce4a2587d6a80a5d548d82d4234325c1098cb9eb9eeb0019faadd654b077a99"),
}
CHECKER = "night9-field-check.ps1"
PACKAGER = "package_night9_field_kit.py"


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def unpack(files, root):
    root.mkdir(exist_ok=False)
    for name, raw in files.items():
        target = root.joinpath(*PurePosixPath(name).parts)
        need(target.resolve().is_relative_to(root.resolve()), "member outside extraction root")
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as stream:
            stream.write(raw)


def fingerprint(root):
    return {p.relative_to(root).as_posix(): (digest(p.read_bytes()), p.stat().st_mtime_ns, p.stat().st_ino)
            for p in root.rglob("*") if p.is_file()}


def checked_run(cmd, output, label, timeout, env=None):
    p = subprocess.run(list(map(str, cmd)), capture_output=True, cwd=output, timeout=timeout, env=env,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    (output / f"{label}.out").write_bytes(p.stdout)
    (output / f"{label}.err").write_bytes(p.stderr)
    if p.returncode:
        raise RuntimeError(f"{label} exited {p.returncode}; see {output / (label + '.err')}")
    return p.stdout


def host_run(shell, checker, candidate, out, flags, exe_sha):
    executable = shutil.which(shell)
    need(executable, f"missing {shell}")
    report_file = out / f"field-{shell}.json"
    checked_run([executable, "-NoLogo", "-NoProfile", "-NonInteractive", "-File", checker, candidate, report_file],
                out, shell, timeout=200)
    r = json.loads(report_file.read_bytes())
    host = r["host_environment"]
    if shell == "powershell":
        need(host["powershell_edition"] == "Desktop" and host["powershell_version"].startswith("5.1."),
             "Windows PowerShell 5.1 was not exercised")
    else:
        need(host["powershell_edition"] == "Core" and int(host["powershell_version"].split(".")[0]) >= 7,
             "PowerShell Core was not exercised")
    need(r["status"] == "LOCAL_OFFLINE_PASS" and r["package_preflight"]["exe_sha256"] == exe_sha,
         f"{shell} did not pass on the expected extracted executable")
    need(all(r["isolated_environment"].get(k) is True for k in (
        "appdata_isolated", "localappdata_isolated", "temp_isolated", "parent_environment_unchanged", "sandbox_removed")),
        "isolation or cleanup failed")
    rows = r["offline_probes"]
    need(len(rows) == len(flags) == 12 and {v["argument"] for v in rows} == flags
         and all(v["status"] == "PASS" and v["exit_code"] == 0 and not v["timed_out"]
                 and v["stopped"] and v["output_matched"] for v in rows), "incomplete offline checks")
    need(r["scope"]["manual_device_checks"] == "NOT_TESTED" and r["manual_device_observations"]
         and all(v["status"] == "NOT_TESTED" for v in r["manual_device_observations"]), "invalid field coverage")
    return shell, {"host": host, "offline_checks_passed": len(rows), "report_sha256": digest(report_file.read_bytes())}


def qualify(kit, out):
    kit, out = kit.resolve(strict=True), out.resolve()
    out.mkdir(exist_ok=False)
    verify_kit(kit)
    raw = kit.read_bytes()
    entries = zip_files(raw, "kit under qualification")
    for tool in (PACKAGER, CHECKER):
        need(entries[f"tools/{tool}"] == (TOOLS / tool).read_bytes(), f"kit contains a different {tool}")
    inner = out / "field kit"
    unpack(entries, inner)
    dirs, exes, sources = {}, {}, {}
    for n in (18, 19):
        stem = f"packages/HarborDock-0.6.0-preview.{n}-"
        b, s = (entries[stem + tail] for tail in ("windows-x64-candidate.zip", "source-candidate.zip"))
        need((digest(b), digest(s)) == ARCHIVES[n], f"nested .{n} archives differ from accepted release")
        dirs[n] = out / f"候选 {n}"
        unpack(zip_files(b, f"portable .{n}"), dirs[n])
        exes[n] = dirs[n] / "HarborDock.exe"
        sources[n] = s
    before = {n: fingerprint(dirs[n]) for n in dirs}
    flags = set(json.loads((dirs[19] / "docs/verification.json").read_bytes())["cli_checks"])
    exe_sha = digest(exes[19].read_bytes())
    rebuilt = out / "rebuilt.zip"
    checked_run([sys.executable, "-B", "-X", "utf8", inner / "tools" / PACKAGER, "rebuild", kit, rebuilt],
                out, "packaged-rebuild", 120)
    need(rebuilt.read_bytes() == raw, "kit rebuilt with its own packager differs")
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        hosts = dict(pool.map(lambda sh: host_run(sh, inner / "tools" / CHECKER, dirs[19], out, flags, exe_sha),
                              ("powershell", "pwsh")))
    prefix = "HarborDesk-0.6.0-preview.19/tools/"
    harness = out / "qualified source tools"
    unpack({k[len(prefix):]: v for k, v in zip_files(sources[19], "qualified .19 source").items()
            if k.startswith(prefix) and k.endswith(".py")}, harness)
    # The native harness uses private desktops and two independent data roots.
    payload = checked_run([sys.executable, "-B", "-X", "utf8", harness / "edge_startup_smoke.py",
                           exes[19], "--previous", exes[18]], out, "actual-nested-rollback", 140)
    rollback = json.loads(payload)
    need(rollback["exe_sha256"] == exe_sha and rollback["previous_sha256"] == digest(exes[18].read_bytes())
         and rollback["checks"]["previous_rollback_then_candidate_restores_saved_edge"] is True
         and rollback["profiles"]["isolated"] is True, "rollback or profile isolation not observed")
    disabled = json.loads(checked_run([sys.executable, "-B", "-X", "utf8", TOOLS / "edge_startup_disable_smoke.py",
                                       "--exe", exes[19], "--output-dir", out / "live-popup"], out, "popup-disable", 60))
    toggled = disabled["checks"]
    need(disabled["status"] == "PASS" and disabled["exe_sha256"] == exe_sha
         and toggled["live_popup_selection"]["selected_from_live_popup"] is True
         and toggled["edge_session_remains_edge_after_disable"] is True and toggled["saved_mode_after_selection"] == "window"
         and toggled["restart_uses_saved_window_mode"] is True and toggled["f8_temporary_toggle_keeps_config_bytes_mtime_size_identity"] is True,
         "live popup did not disable the next-launch preference independently of the running window")
    need(all(fingerprint(dirs[n]) == before[n] for n in dirs), "extracted release files changed")
    proof = dict(kit_sha256=digest(raw), kit_bytes=len(raw), packaged_checker_sha256=digest(entries[f"tools/{CHECKER}"]),
                 packaged_rebuild_byte_identical=True, pair_extracted_unchanged=True, hosts=hosts,
                 real_popup_disable=toggled,
                 rollback={"from_19_to_18_and_back": True, "prior_exe_sha256": rollback["previous_sha256"],
                           "candidate_exe_sha256": exe_sha, "two_profiles": True, "native_report_sha256": digest(payload)},
                 manual_devices="NOT_TESTED", passed=True)
    with (out / "qualification.json").open("x", encoding="utf8", newline="\n") as f:
        json.dump(proof, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return proof


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("kit_zip", type=Path)
    ap.add_argument("new_evidence_directory", type=Path)
    args = ap.parse_args()
    if os.name != "nt" or not __debug__:
        ap.error("run on Windows without python -O")
    print(json.dumps(qualify(args.kit_zip, args.new_evidence_directory), indent=2))
