"""固定提交 push 与四线程匿名 raw 下载；凭据只留进程内存。"""
from __future__ import annotations

import base64
import concurrent.futures
import os
from pathlib import Path
import shutil
import subprocess
import time
from urllib.parse import quote
from urllib.request import Request, build_opener, HTTPSHandler, ProxyHandler, HTTPRedirectHandler

from contracts import REMOTE, RAW, BRANCH, HEX40, Error, need, sha, blob_sha, save_new, safe_path
from git_release import git_environment


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise Error("匿名固定 raw URL 不接受跳转")


def anonymous_request(url):
    need(url.startswith(RAW + "/"), "匿名请求必须使用固定仓库 raw HTTPS")
    request = Request(url, headers={"User-Agent": "HarborDock-Publication45-48/1.0", "Connection": "close"})
    need(not {k.casefold() for k, _ in request.header_items()} & {"authorization", "cookie", "proxy-authorization"},
         "匿名请求携带身份信息")
    return request


def fetch(url, expected_bytes, partial):
    # 不使用环境代理、netrc、CookieJar、Git credential 或全局 urlopen handler。
    opener = build_opener(ProxyHandler({}), HTTPSHandler(), NoRedirect())
    request = anonymous_request(url)
    with opener.open(request, timeout=45) as response:
        need(response.status == 200 and response.geturl() == url, "固定匿名 URL/HTTP状态变化")
        with Path(partial).open("xb") as stream:
            remaining = expected_bytes + 1
            while remaining:
                chunk = response.read(min(1024 * 1024, remaining))
                if not chunk:
                    break
                stream.write(chunk)
                remaining -= len(chunk)
    return Path(partial).read_bytes()


def fetch_all(proof, out, fetcher=fetch):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=False)
    commit = proof["commit"]
    need(HEX40.fullmatch(commit), "匿名读回要求完整固定commit")

    def download(index, row):
        folder = out / f"path-{index:04d}"
        folder.mkdir()
        name = safe_path(row["path"])
        url = RAW + "/" + commit + "/" + quote(name, safe="/")
        for attempt in range(1, 4):
            started = time.monotonic()
            part = folder / f"attempt-{attempt}.raw"
            try:
                data = fetcher(url, row["bytes"], part)
                # fixture fetcher 也必须把实际响应落盘，失败响应仍独立保存。
                if not part.exists():
                    with part.open("xb") as stream:
                        stream.write(data)
                need(part.read_bytes() == data and len(data) == row["bytes"] and sha(data) == row["sha256"] and
                     blob_sha(data) == row["git_blob_sha1"], "匿名固定 blob 长度/SHA256/Git SHA1 不符")
                record = {"path": name, "url": url, "http_status": 200, "anonymous": True,
                          "attempt": attempt, "bytes": len(data), "sha256": sha(data),
                          "git_blob_sha1": blob_sha(data), "raw_path": str(part),
                          "elapsed_seconds": round(time.monotonic() - started, 3)}
                save_new(folder / f"attempt-{attempt}.json", {"passed": True, **record})
                return name, part, record
            except Exception as exc:
                save_new(folder / f"attempt-{attempt}.json", {"passed": False, "path": name, "url": url,
                         "anonymous": True, "error": type(exc).__name__ + ": " + str(exc),
                         "partial_path": str(part), "partial_preserved": part.exists()})
                if attempt == 3:
                    raise
    paths, records, errors = {}, [], []
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        futures = {pool.submit(download, i, row): row["path"] for i, row in enumerate(proof["files"])}
        for future in concurrent.futures.as_completed(futures):
            try:
                name, path, record = future.result()
                paths[name] = path
                records.append(record)
            except Exception as exc:
                errors.append({"path": futures[future], "error": type(exc).__name__ + ": " + str(exc)})
    result = {"schema": 1, "passed": not errors, "commit": commit, "anonymous": True, "threads": 4,
              "files": sorted(records, key=lambda r: r["path"]), "errors": errors}
    save_new(out / "downloads.json", result)
    need(not errors, "匿名读回失败；每次响应及错误已独立保留")
    return paths, result


def push_environment(token):
    need(isinstance(token, str) and token and "\n" not in token and "\r" not in token, "凭据缺失或格式错误")
    header = base64.b64encode(("x-access-token:" + token).encode("utf8")).decode("ascii")
    env = git_environment({"GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader",
                           "GIT_CONFIG_VALUE_0": "AUTHORIZATION: basic " + header})
    # Git 的 trace 变量非空（包括 '0'）可能开启 verbose；彻底删除。
    for key in list(env):
        if key.upper().startswith("GIT_TRACE") or key.upper() == "GIT_CURL_VERBOSE":
            env.pop(key)
    return env


def build_push_command(binary, repo, commit):
    need(HEX40.fullmatch(commit), "push 要求固定完整 commit")
    return [binary, "-C", str(repo), "-c", "http.sslBackend=openssl", "-c", "http.version=HTTP/1.1",
            "-c", "credential.helper=", "-c", "credential.useHttpPath=true", "-c", "http.extraheader=",
            "-c", "http.lowSpeedLimit=1024", "-c", "http.lowSpeedTime=40", "push", "--porcelain", "origin",
            commit + ":refs/heads/" + BRANCH]


def push_fixed(repo, proof, out):
    """调用者必须已在共享 Desktop/Job 内；整个 worker 由180秒外层限制。"""
    out = Path(out)
    out.mkdir()
    binary = shutil.which("git.exe") or shutil.which("git")
    need(binary, "要求已安装 Git")
    credential = None
    fields = {}
    env = {}
    token = header = None
    try:
        # Existing GitHub credentials may be host-scoped.  Lookup uses that
        # stored scope; the only network push remains the audited fixed repo/ref.
        lookup = [binary, "-C", str(repo), "-c", "credential.useHttpPath=false", "credential", "fill"]
        original_config = os.environ.get("HARBOR_PUBLICATION_CREDENTIAL_CONFIG")
        lookup_env = git_environment({"GIT_CONFIG_GLOBAL": original_config} if original_config else {})
        credential = subprocess.run(lookup, input=b"protocol=https\nhost=github.com\npath=gypg/HarborDesk.git\n\n",
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=lookup_env, timeout=30,
                                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        need(credential.returncode == 0, "现有仓库专用 credential fill 失败")
        fields = dict(line.split("=", 1) for line in credential.stdout.decode("utf8").splitlines() if "=" in line)
        need(fields.get("host", "github.com") == "github.com" and
             fields.get("path", "gypg/HarborDesk.git") == "gypg/HarborDesk.git", "凭据仓库作用域不符")
        token = fields.get("password")
        env = push_environment(token)
        header = env["GIT_CONFIG_VALUE_0"].split("basic ", 1)[1]
        command = build_push_command(binary, repo, proof["commit"])
        process = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 env=env, timeout=140, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        # 所有原始身份字段在落盘前删除；凭据 fill 响应本身永不落盘。
        for leaf, raw in (("stdout.log", process.stdout), ("stderr.log", process.stderr)):
            for secret in (token, header, "x-access-token:" + token):
                raw = raw.replace(secret.encode("utf8"), b"[credential-redacted]")
            with (out / leaf).open("xb") as stream:
                stream.write(raw)
        record = {"schema": 1, "passed": process.returncode == 0, "commit": proof["commit"],
                  "repository": REMOTE, "refspec": command[-1], "exit_code": process.returncode,
                  "natural_exit": True, "credential": "existing repository credential; memory only",
                  "transport": proof["transport"], "trace_variables_absent": True}
        save_new(out / "receipt.json", record)
        need(process.returncode == 0, "固定 commit push 非零退出；脱敏日志已保存")
        return record
    except subprocess.TimeoutExpired as exc:
        save_new(out / "timeout.json", {"passed": False, "natural_exit": False, "error": "bounded push timeout"})
        raise Error("固定 push 超时；外层自有 Job 负责清理") from exc
    finally:
        fields.clear()
        env.clear()
        credential = token = header = None
