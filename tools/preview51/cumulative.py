"""Extend the frozen cumulative builder with actual-current-input Rust audit counts."""
from pathlib import Path
import importlib.util
import inspect
import hashlib
import json

HERE = Path(__file__).resolve().parent
builder = HERE.parent / "cumulative-batch/build.py"
if not builder.is_file():
    raise RuntimeError("Frozen cumulative-batch/build.py required beside preview51")
spec = importlib.util.spec_from_file_location("harbor_g1_cumulative50", builder)
B = importlib.util.module_from_spec(spec)
spec.loader.exec_module(B)
original_execute = inspect.getsource(B.execute)
new_execute = original_execute
old = '        if "tests" in config:\n            audit = summarize(folder)'
new = '        if "tests" in config or config.get("current_tests", False):\n            audit = summarize(folder)'
assert new_execute.count(old) == 1
new_execute = new_execute.replace(old, new)
old = '''            expected = config["tests"]
            ok = bool(ok and passed(execution, audit, preserved)
                and audit["top_level_summary"]["passed"] == expected["passed"]
                and audit["top_level_summary"]["ignored"] == expected["ignored"]
                and audit["top_level_completed_targets"] == expected["targets"])'''
new = '''            ok = bool(ok and passed(execution, audit, preserved))
            if "tests" in config:
                expected = config["tests"]
                ok = bool(ok and audit["top_level_summary"]["passed"] == expected["passed"]
                    and audit["top_level_summary"]["ignored"] == expected["ignored"]
                    and audit["top_level_completed_targets"] == expected["targets"])
            else:
                # Counts are read from this new full input, never summed from
                # different candidates. Cargo's explicit workspace/all-targets
                # command and complete target starts/completions govern coverage.
                ok = bool(ok and audit["top_level_summary"]["failed"] == 0
                    and audit["top_level_summary"]["ignored"] == config["expected_ignored"]
                    and audit["top_level_summary"]["passed"] >= config["minimum_passed"]
                    and audit["top_level_completed_targets"] >= config["minimum_targets"])'''
assert new_execute.count(old) == 1
new_execute = new_execute.replace(old, new)
exec(compile(new_execute, str(Path(__file__)), "exec"), B.__dict__)
base_run = B.run


def run(source, target, output, timeout, **kwargs):
    extra = dict(kwargs.pop("extra_env", {}) or {})
    extra["PSModuleAnalysisCachePath"] = str(output / "ModuleAnalysisCache.bin")
    rustdoc = extra.get("RUSTDOC") or B.SHARED.tool("rustdoc")
    extra.setdefault("RUSTUP_HOME", str(Path(rustdoc).parents[3]))
    command = kwargs.get("command") or []
    if len(command) > 1 and command[1] == "test":
        # A bounded concurrency assertion measures the writer/snapshot protocol,
        # not unrelated durable I/O in the external evidence archive.
        owner = Path(extra["RUSTUP_HOME"]).resolve(strict=True).parent / ".harbor-qa" / "c51"
        runtime_temp = owner / hashlib.sha256(str(output.resolve()).encode("utf8")).hexdigest()[:16] / "temp"
        if (runtime_temp.is_relative_to(source.resolve()) or source.resolve().is_relative_to(runtime_temp)
                or runtime_temp.is_relative_to(target.resolve()) or target.resolve().is_relative_to(runtime_temp)):
            raise RuntimeError("Cumulative QA TEMP must be disjoint from frozen source and target")
        if len(str(runtime_temp).encode("utf-16le")) // 2 > 90:
            raise RuntimeError("Cumulative QA TEMP must keep original deep ShellLink fixtures usable")
        runtime_temp.mkdir(parents=True, exist_ok=False)
        with (output / "qa-temp51.json").open("x", encoding="utf8", newline="\n") as stream:
            json.dump(dict(schema=1, temporary_root=str(runtime_temp), cargo_command_unchanged=True,
                           source_and_target_disjoint=True), stream, ensure_ascii=False, indent=2)
            stream.write("\n")
        extra.update(TEMP=str(runtime_temp), TMP=str(runtime_temp))
    return base_run(source, target, output, timeout, extra_env=extra, **kwargs)


B.run = run
if __name__ == "__main__":
    raise SystemExit(B.main())
