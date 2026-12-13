"""Extend the frozen cumulative builder with actual-current-input Rust audit counts."""
from pathlib import Path
import importlib.util
import inspect

HERE = Path(__file__).resolve().parent
builder = HERE.parent / "cumulative-batch/build.py"
if not builder.is_file():
    builder = Path(r"C:\Users\GYP\.codex\worktrees\harbor-night9\HarborDesk\tools\cumulative-batch\build.py")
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
    return base_run(source, target, output, timeout, extra_env=extra, **kwargs)


B.run = run
if __name__ == "__main__":
    raise SystemExit(B.main())
