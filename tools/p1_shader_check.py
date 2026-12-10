"""Build and execute the unmodified upstream WARP regression on synthetic textures."""

import argparse
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NATIVE = ROOT / "desktop/lume/native-rebuild"


def devenv():
    pf = Path(os.environ["ProgramFiles(x86)"])
    vswhere = pf / "Microsoft Visual Studio/Installer/vswhere.exe"
    vs = Path(
        subprocess.check_output(
            [
                vswhere,
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
                "-utf8",
            ]
        )
        .decode("utf-8-sig")
        .strip()
    )
    vc = vs / "VC/Auxiliary/Build/vcvars64.bat"
    assert vc.is_file(), vc
    # /U applies to CMD's SET output, so paths such as the Chinese project root survive intact.
    buf = subprocess.check_output(
        f'cmd.exe /d /u /c call "{vc}" >nul && set', shell=False
    )
    env = dict(os.environ)
    for row in buf.decode("utf-16le").splitlines():
        if "=" in row and not row.startswith("="):
            k, v = row.split("=", 1)
            env[k.upper()] = v
    return env


def check(out):
    out.mkdir(parents=True, exist_ok=True)
    env = devenv()
    cl = next(
        (
            Path(v) / "cl.exe"
            for v in env["PATH"].split(";")
            if (Path(v) / "cl.exe").is_file()
        ),
        None,
    )
    assert cl
    for stem in ("material_shader_test", "material_studio_shader_test"):
        src = NATIVE / "tests/unit" / (stem + ".cpp")
        exe = out / (stem + ".exe")
        cmd = [
            str(cl),
            "/nologo",
            "/EHsc",
            "/utf-8",
            "/std:c++20",
            "/O2",
            "/MT",
            "/DNOMINMAX",
            "/I" + str(NATIVE),
            "/I" + str(ROOT / "handoff/evidence/p0"),
            str(src),
            "/Fo" + str(out / (stem + ".obj")),
            "/Fe" + str(exe),
            "/link",
            "d3d11.lib",
            "d3dcompiler.lib",
            "dxgi.lib",
        ]
        subprocess.run(cmd, cwd=out, env=env, check=True)
        subprocess.run([exe], cwd=out, env=env, check=True, timeout=180)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path)
    check(p.parse_args().out.resolve())
