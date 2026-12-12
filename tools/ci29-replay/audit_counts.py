"""分别核对 Cargo 顶层测试与继承 stdout 的子进程测试，保留原始汇总。"""
import argparse
import json
from pathlib import Path
import re


START = re.compile(r"^running (\d+) tests?$")
RESULT = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
    r"(\d+) measured; (\d+) filtered out;.*$")
TEST = re.compile(r"^test (.+) \.\.\. (ok|FAILED|ignored)(?:[,\s]|$)")
KEYS = ("passed", "failed", "ignored", "measured", "filtered_out")


def summarize(run):
    text = (run / "stdout.log").read_text("utf-8-sig", errors="replace")
    stderr = (run / "stderr.log").read_text("utf-8-sig", errors="replace")
    commands = re.findall(r"^\s+Running (.+) \((.+\.exe)\)\s*$", stderr, re.MULTILINE)
    stack, suites, ignored, guard_tests = [], [], [], []
    top_index = 0
    for number, line in enumerate(text.splitlines(), 1):
        begin = START.match(line)
        if begin:
            if not stack:
                top_index += 1
            stack.append({"depth": len(stack) + 1, "declared_tests": int(begin[1]),
                          "first_line": number, "top_index": top_index})
            continue
        test = TEST.match(line)
        if test and stack:
            row = {"name": test[1], "status": test[2], "line": number,
                   "depth": len(stack), "top_index": top_index}
            if test[2] == "ignored":
                ignored.append(row)
            if len(stack) == 1 and "test_thread::tests::" in test[1]:
                guard_tests.append(row)
        end = RESULT.match(line)
        if end:
            if not stack:
                raise ValueError(f"result without a running suite at line {number}")
            suite = stack.pop()
            suite.update(dict(zip(KEYS, map(int, end.groups()[1:]))), last_line=number, status=end[1])
            if suite["depth"] == 1 and suite["top_index"] <= len(commands):
                suite["cargo_target"], suite["executable"] = commands[suite["top_index"] - 1]
            if sum(suite[key] for key in ("passed", "failed", "ignored", "measured")) != suite["declared_tests"]:
                raise ValueError(f"declared/result count mismatch at line {number}")
            suites.append(suite)

    def totals(rows):
        return {key: sum(row[key] for row in rows) for key in KEYS}

    top = [row for row in suites if row["depth"] == 1]
    nested = [row for row in suites if row["depth"] > 1]
    return {
        "run": str(run), "raw_summary": totals(suites), "top_level_summary": totals(top),
        "nested_summary": totals(nested), "top_level_completed_targets": len(top),
        "cargo_reported_targets": len(commands), "pending_suites": stack,
        "all_reported_targets_completed": not stack and len(top) == len(commands),
        "new_guard_tests_passed": sum(row["status"] == "ok" for row in guard_tests),
        "top_level_ignored": [row for row in ignored if row["depth"] == 1],
        "nested_suites": nested, "top_level_suites": sorted(top, key=lambda row: row["top_index"]),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    result = summarize(args.run.resolve(strict=True))
    if args.receipt:
        with args.receipt.open("x", encoding="utf-8") as stream:
            json.dump(result, stream, ensure_ascii=False, indent=2)
    print(json.dumps({key: value for key, value in result.items()
                      if key not in ("nested_suites", "top_level_suites", "top_level_ignored")}, ensure_ascii=False))


if __name__ == "__main__":
    main()
