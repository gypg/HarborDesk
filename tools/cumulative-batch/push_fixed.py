"""Push a fixed reviewed Git commit with bounded Job-owned GitHub preauthentication."""
import argparse
import base64
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("bounded_push_runner", HERE.parent / "preview36/build.py")
SHARED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SHARED)


def main(worktree, expected_commit, branch, out, target):
    require = SHARED.require
    require(re.fullmatch("[0-9a-f]{40}", expected_commit), "Fixed full local commit required")
    require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9/_-]+", branch), "Explicit branch required")
    git = shutil.which("git.exe")
    require(git is not None, "Installed Git required")
    def query(*args):
        return subprocess.check_output([git, "-C", str(worktree), *args], timeout=20).decode().strip()
    require(query("rev-parse", "HEAD") == expected_commit and query("branch", "--show-current") == branch,
            "Local branch changed since review")
    require(query("remote", "get-url", "--push", "origin") == "https://github.com/gypg/HarborDesk.git",
            "Explicit HarborDesk GitHub remote required")
    require(not out.exists() and not any(out.is_relative_to(path) or path.is_relative_to(out) for path in (worktree, target)),
            "Fresh external push receipt directory required")
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="never")
    credential = subprocess.run([git, "-C", str(worktree), "credential", "fill"],
        input=b"protocol=https\nhost=github.com\npath=gypg/HarborDesk.git\n\n", capture_output=True,
        env=env, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    require(credential.returncode == 0, "Repository-specific credential lookup failed")
    fields = dict(line.split("=", 1) for line in credential.stdout.decode().splitlines() if "=" in line)
    require(fields.get("password"), "Repository-specific GitHub credential required")
    authentication = base64.b64encode((fields.get("username", "x-access-token") + ":" + fields["password"]).encode()).decode()
    # Neither credentials nor this environment header are written to receipts or command arguments.
    extra = dict(GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="never", GIT_CONFIG_COUNT="2",
        GIT_CONFIG_KEY_0="credential.helper", GIT_CONFIG_VALUE_0="", GIT_CONFIG_KEY_1="http.https://github.com/.extraheader",
        GIT_CONFIG_VALUE_1="AUTHORIZATION: basic " + authentication)
    out.mkdir(parents=True)
    execution = SHARED.run(worktree, target, out, 120, command=[git, "-C", str(worktree), "-c", "http.sslBackend=openssl",
        "-c", "http.version=HTTP/1.1", "-c", "http.lowSpeedLimit=1024", "-c", "http.lowSpeedTime=40",
        "push", "origin", branch], extra_env=extra, idle_timeout=90, test_idle_only=False)
    result = dict(schema=1, kind="fixed_bounded_preauthenticated_git_push", commit=expected_commit, branch=branch,
        authentication="existing repository-specific credential; memory-only header", execution=execution,
        local_commit_preserved=query("rev-parse", "HEAD") == expected_commit,
        logs={name: SHARED.sha(out / name) for name in ("stdout.log", "stderr.log")})
    result["passed"] = bool(execution["exit_code"] == 0 and execution["natural_exit"]
                             and execution["isolation_checks_passed"] and result["local_commit_preserved"])
    with (out / "receipt.json").open("x", encoding="utf8", newline="\n") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    print(json.dumps(dict(passed=result["passed"], commit=expected_commit, natural_exit=execution["natural_exit"],
                          job_empty=execution["job_empty_after_cleanup"])), flush=True)
    print((out / "stderr.log").read_text("utf8")[-1500:])
    return result["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("worktree", "out", "target-cache"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--branch", required=True)
    options = parser.parse_args()
    raise SystemExit(0 if main(options.worktree.resolve(strict=True), options.commit, options.branch,
                              options.out.resolve(), options.target_cache.resolve(strict=True)) else 1)
