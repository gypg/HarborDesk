"""Independent JSON/JSONL oracle for the .17 task-series recurrence contract.

The calculation is deliberately independent of the Rust crates.  It uses only
Python's proleptic-Gregorian ``datetime.date`` arithmetic and the public JSON
shape documented in ``--help``.  No clock, timezone, user profile, or Todo
file is read.

The source audit in this module is based on the Lume native-rebuild sources:
``core/todo/todo_time.cpp`` and ``core/todo/todo_model.cpp``.  The Lume
successor helper is included for source-policy tests; the command-line oracle
itself evaluates the .17 contract so that an exported .17 result can be
checked without importing or executing HarborDesk code.
"""

from __future__ import annotations

import argparse
import calendar
import json
import sys
from dataclasses import dataclass
from datetime import date, timedelta
from pathlib import Path
from typing import Any, Iterable, Mapping, Sequence


MAX_RANGE_DAYS = 3_660
FREQUENCIES = ("daily", "weekdays", "weekly", "monthly")


class OracleInputError(ValueError):
    """A fixture or exported-record error with a user-facing message."""


@dataclass(frozen=True)
class Rule:
    source_id: str
    start: date
    end: date | None
    frequency: str
    interval: int
    exceptions: dict[date, str]


def _field(value: Mapping[str, Any], *names: str) -> Any:
    for name in names:
        if name in value:
            return value[name]
    return None


def parse_date(value: Any, field_name: str = "date") -> date:
    if not isinstance(value, str) or len(value) != 10:
        raise OracleInputError(f"{field_name}: expected exact YYYY-MM-DD text")
    try:
        parsed = date.fromisoformat(value)
    except ValueError as error:
        raise OracleInputError(f"{field_name}: invalid Gregorian date {value!r}") from error
    if parsed.isoformat() != value:
        raise OracleInputError(f"{field_name}: expected zero-padded YYYY-MM-DD text")
    return parsed


def date_text(value: date) -> str:
    return value.isoformat()


def days_in_month(year: int, month: int) -> int:
    if not 1 <= year <= 9999 or not 1 <= month <= 12:
        raise OracleInputError("date: year or month outside 0001..9999")
    return calendar.monthrange(year, month)[1]


def _parse_frequency(rule: Mapping[str, Any]) -> tuple[str, int]:
    raw = _field(rule, "frequency", "kind", "type")
    interval_value: Any = _field(rule, "interval", "interval_days", "interval_weeks", "interval_months")
    if isinstance(raw, Mapping):
        kind = _field(raw, "kind", "frequency", "type")
        if interval_value is None:
            interval_value = _field(raw, "interval", "interval_days", "interval_weeks", "interval_months")
    else:
        kind = raw
    if not isinstance(kind, str):
        raise OracleInputError("rule.frequency: expected daily, weekdays, weekly, or monthly")
    frequency = kind.strip().lower().replace("_", "-")
    aliases = {"workdays": "weekdays", "business-days": "weekdays"}
    frequency = aliases.get(frequency, frequency)
    if frequency not in FREQUENCIES:
        raise OracleInputError(f"rule.frequency: unknown frequency {kind!r}")
    if interval_value is None:
        interval = 1
    elif isinstance(interval_value, bool) or not isinstance(interval_value, int):
        raise OracleInputError("rule.interval: expected a positive integer")
    else:
        interval = interval_value
    if interval < 1:
        raise OracleInputError("rule.interval: expected a positive integer")
    # The .17 public Frequency::Weekdays has no interval parameter.  Accepting
    # an omitted interval is useful for its stored form, but a non-one value
    # would silently invent a rule that the crate cannot represent.
    if frequency == "weekdays" and interval != 1:
        raise OracleInputError("rule.interval: .17 weekdays has no interval; use 1")
    return frequency, interval


def _exception_state(value: Any, field_name: str) -> str:
    if isinstance(value, Mapping):
        value = _field(value, "state", "action", "kind")
    if value is None:
        value = "skip"
    if not isinstance(value, str) or value.lower() not in ("done", "skip"):
        raise OracleInputError(f"{field_name}: expected done or skip")
    return value.lower()


def _parse_exceptions(raw: Any) -> dict[date, str]:
    if raw is None:
        return {}
    result: dict[date, str] = {}
    if isinstance(raw, Mapping):
        items: Iterable[tuple[Any, Any]] = raw.items()
    elif isinstance(raw, list):
        converted: list[tuple[Any, Any]] = []
        for index, item in enumerate(raw):
            if isinstance(item, str):
                converted.append((item, "skip"))
            elif isinstance(item, Mapping):
                item_date = _field(item, "date", "occurrence_date", "occurrenceDate")
                if item_date is None:
                    raise OracleInputError(f"rule.exceptions[{index}]: missing date")
                converted.append((item_date, item))
            else:
                raise OracleInputError(f"rule.exceptions[{index}]: expected date or object")
        items = converted
    else:
        raise OracleInputError("rule.exceptions: expected an object or list")
    for raw_date, raw_state in items:
        parsed = parse_date(raw_date, "rule.exceptions date")
        result[parsed] = _exception_state(raw_state, f"rule.exceptions[{parsed}]")
    return result


def _rule_object(record: Mapping[str, Any]) -> Mapping[str, Any]:
    nested = record.get("rule")
    if nested is not None:
        if not isinstance(nested, Mapping):
            raise OracleInputError("rule: expected an object")
        return nested
    return record


def parse_rule(record: Mapping[str, Any], index: int = 0) -> Rule:
    rule = _rule_object(record)
    source_id = _field(rule, "source_id", "sourceId", "series_id", "seriesId", "id")
    if source_id is None:
        source_id = _field(record, "source_id", "sourceId", "series_id", "seriesId", "id")
    if not isinstance(source_id, str) or not source_id:
        raise OracleInputError(f"case {index}: rule.source_id is required")
    raw_start = _field(rule, "start", "start_date", "startDate", "anchor_date", "anchorDate", "due_date", "dueDate", "anchor")
    if raw_start is None:
        raw_start = _field(record, "start", "start_date", "startDate", "anchor_date", "anchorDate", "due_date", "dueDate")
    start = parse_date(raw_start, "rule.start")
    raw_end = _field(rule, "end", "end_date", "endDate")
    end = None if raw_end is None else parse_date(raw_end, "rule.end")
    if end is not None and end < start:
        raise OracleInputError("rule.end: must be on or after rule.start")
    frequency, interval = _parse_frequency(rule)
    exceptions = _parse_exceptions(_field(rule, "exceptions", "exception_dates", "exceptionDates"))
    for exception_date in exceptions:
        if exception_date < start or (end is not None and exception_date > end):
            raise OracleInputError(
                f"rule.exceptions: {exception_date.isoformat()} lies outside the inclusive rule bounds"
            )
    return Rule(source_id, start, end, frequency, interval, exceptions)


def _window(record: Mapping[str, Any]) -> tuple[date, date]:
    raw_window = record.get("window")
    window: Mapping[str, Any]
    if raw_window is None:
        window = record
    elif isinstance(raw_window, Mapping):
        window = raw_window
    else:
        raise OracleInputError("window: expected an object")
    raw_from = _field(window, "from", "from_date", "fromDate", "query_from", "queryFrom")
    raw_through = _field(window, "through", "to", "to_date", "toDate", "through_date", "throughDate", "query_through", "queryThrough")
    if raw_from is None and _field(window, "date") is not None:
        raw_from = raw_through = window["date"]
    if raw_from is None or raw_through is None:
        raise OracleInputError("window: provide inclusive from and through dates")
    first = parse_date(raw_from, "window.from")
    last = parse_date(raw_through, "window.through")
    if last < first:
        raise OracleInputError("window: through must be on or after from")
    if (last - first).days + 1 > MAX_RANGE_DAYS:
        raise OracleInputError(f"window: inclusive range exceeds {MAX_RANGE_DAYS} days")
    return first, last


def _is_occurrence(rule: Rule, value: date) -> bool:
    if value < rule.start or (rule.end is not None and value > rule.end):
        return False
    if rule.frequency == "daily":
        return (value - rule.start).days % rule.interval == 0
    if rule.frequency == "weekdays":
        return value.weekday() < 5
    if rule.frequency == "weekly":
        start_week = rule.start - timedelta(days=rule.start.weekday())
        week_number = (value - start_week).days // 7
        return value.weekday() == rule.start.weekday() and week_number % rule.interval == 0
    month_delta = (value.year - rule.start.year) * 12 + value.month - rule.start.month
    if month_delta < 0 or month_delta % rule.interval != 0:
        return False
    return value.day == min(rule.start.day, days_in_month(value.year, value.month))


def occurrences(rule: Rule, first: date, last: date) -> list[dict[str, Any]]:
    """Return canonical .17 projected rows in deterministic order."""
    lower = max(first, rule.start)
    upper = min(last, rule.end) if rule.end is not None else last
    if upper < lower:
        return []
    rows: list[dict[str, Any]] = []
    value = lower
    while True:
        if _is_occurrence(rule, value):
            state = rule.exceptions.get(value, "pending")
            if state != "skip":
                rows.append(
                    {
                        "date": date_text(value),
                        "occurrence_id": f"{rule.source_id}/{date_text(value)}",
                        "is_anchor": value == rule.start,
                        "state": state,
                    }
                )
        # datetime.date(9999, 12, 31) is Python's date.max.  Checking the
        # inclusive upper bound before adding a day avoids overflowing even
        # when the query itself ends at that date.
        if value == upper:
            break
        value += timedelta(days=1)
    return rows


def _source_next_date(value: date, frequency: str, interval: int) -> date:
    """Date-only projection of Lume's NextOccurrence policy.

    Lume actually applies daily/weekly increments in milliseconds through a
    local-time port.  This helper captures its civil-date decisions and omits
    timezone/DST resolution, which is intentionally outside this oracle.
    """
    if frequency == "daily":
        return value + timedelta(days=interval)
    if frequency == "weekly":
        return value + timedelta(days=7 * interval)
    if frequency == "weekdays":
        remaining = interval
        result = value
        while remaining:
            result += timedelta(days=1)
            if result.weekday() < 5:
                remaining -= 1
        return result
    month_index = value.year * 12 + value.month - 1 + interval
    year, month_zero = divmod(month_index, 12)
    month = month_zero + 1
    return date(year, month, min(value.day, days_in_month(year, month)))


def lume_next_date(value: date | str, frequency: str, interval: int = 1) -> date:
    """Expose the statically parsed Lume date policy for focused QA tests."""
    if isinstance(value, str):
        value = parse_date(value)
    frequency = frequency.lower()
    if frequency not in FREQUENCIES or interval < 1:
        raise OracleInputError("Lume successor requires a supported frequency and positive interval")
    if interval > 365:
        raise OracleInputError("Lume recurrence interval must be in 1..365")
    if value.year == 9999 and frequency in ("daily", "weekly"):
        raise OracleInputError("Lume successor leaves the supported date range")
    try:
        return _source_next_date(value, frequency, interval)
    except (OverflowError, ValueError) as error:
        raise OracleInputError("Lume successor leaves the supported date range") from error


def _parse_rules(record: Mapping[str, Any], index: int) -> list[Rule]:
    raw_rules = record.get("rules")
    if raw_rules is None:
        return [parse_rule(record, index)]
    if isinstance(raw_rules, Mapping):
        values: list[Mapping[str, Any]] = []
        for source_id, raw_rule in raw_rules.items():
            if not isinstance(raw_rule, Mapping):
                raise OracleInputError(f"rules[{source_id!r}]: expected an object")
            item = dict(raw_rule)
            item.setdefault("source_id", source_id)
            values.append(item)
        raw_rules = values
    if not isinstance(raw_rules, list) or not raw_rules:
        raise OracleInputError("rules: expected a non-empty list or task-series-v1 rules object")
    if not all(isinstance(item, Mapping) for item in raw_rules):
        raise OracleInputError("rules: every rule must be an object")
    return [parse_rule(item, index) for item in raw_rules]


def oracle_case(record: Mapping[str, Any], index: int = 0) -> list[dict[str, Any]]:
    if not isinstance(record, Mapping):
        raise OracleInputError(f"case {index}: expected a JSON object")
    first, last = _window(record)
    rows: list[dict[str, Any]] = []
    for rule in _parse_rules(record, index):
        rows.extend(occurrences(rule, first, last))
    rows.sort(key=lambda row: (row["date"], row["occurrence_id"]))
    return rows


def _observed_value(record: Mapping[str, Any]) -> tuple[str | None, Any]:
    for name in ("actual", "occurrences", "projected", "result"):
        if name in record:
            value = record[name]
            if isinstance(value, Mapping):
                nested = _field(value, "occurrences", "projected", "rows")
                if nested is not None:
                    value = nested
            return name, value
    return None, None


def _canonical_observed(value: Any) -> tuple[list[dict[str, Any]], set[str]]:
    if not isinstance(value, list):
        raise OracleInputError("actual: expected a list of occurrence rows")
    rows: list[dict[str, Any]] = []
    fields: set[str] = {"date"}
    for index, item in enumerate(value):
        if isinstance(item, str):
            rows.append({"date": date_text(parse_date(item, f"actual[{index}]"))})
            continue
        if not isinstance(item, Mapping):
            raise OracleInputError(f"actual[{index}]: expected a date or object")
        nested = item.get("occurrence")
        source: Mapping[str, Any] = nested if isinstance(nested, Mapping) else item
        raw_date = _field(source, "date", "occurrence_date", "occurrenceDate")
        if raw_date is None:
            raise OracleInputError(f"actual[{index}]: missing date")
        row: dict[str, Any] = {"date": date_text(parse_date(raw_date, f"actual[{index}].date"))}
        raw_id = _field(source, "occurrence_id", "occurrenceId", "projection_id", "projectionId")
        if raw_id is not None:
            if not isinstance(raw_id, str):
                raise OracleInputError(f"actual[{index}].occurrence_id: expected text")
            row["occurrence_id"] = raw_id
            fields.add("occurrence_id")
        raw_anchor = _field(source, "is_anchor", "isAnchor", "anchor")
        if raw_anchor is not None:
            if not isinstance(raw_anchor, bool):
                raise OracleInputError(f"actual[{index}].is_anchor: expected boolean")
            row["is_anchor"] = raw_anchor
            fields.add("is_anchor")
        raw_state = _field(source, "state", "projection_state")
        if raw_state is not None:
            if not isinstance(raw_state, str) or raw_state.lower() not in ("pending", "done"):
                raise OracleInputError(f"actual[{index}].state: expected pending or done")
            row["state"] = raw_state.lower()
            fields.add("state")
        rows.append(row)
    return rows, fields


def compare_rows(expected: Sequence[Mapping[str, Any]], actual: Any) -> list[dict[str, Any]]:
    observed, fields = _canonical_observed(actual)
    differences: list[dict[str, Any]] = []
    if len(expected) != len(observed):
        differences.append({"kind": "length", "oracle": len(expected), "actual": len(observed)})
    for index, (want, got) in enumerate(zip(expected, observed)):
        for field in sorted(fields):
            if got.get(field) != want.get(field):
                differences.append({"index": index, "field": field, "oracle": want.get(field), "actual": got.get(field)})
    return differences


def evaluate_case(record: Mapping[str, Any], index: int = 0) -> dict[str, Any]:
    result: dict[str, Any] = {"case": record.get("case", index)}
    expected = oracle_case(record, index)
    result["oracle"] = expected
    observed_name, observed = _observed_value(record)
    if observed_name is None:
        result["match"] = None
        result["observed"] = None
        return result
    result["observed_field"] = observed_name
    result["match"] = not bool(compare_rows(expected, observed))
    result["differences"] = compare_rows(expected, observed)
    return result


SOURCE_AUDIT: dict[str, Any] = {
    "oracle": "harbordesk-series-contract-v1",
    "comparison_basis": "static-source-reading",
    "runtime_upstream": "not_run",
    "source_files": [
        "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/todo/todo_time.cpp",
        "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/core/todo/todo_model.cpp",
        "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/tests/unit/todo_core_test.cpp",
        "01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/tests/unit/todo_repository_cases.h",
    ],
    "lume_policy": {
        "daily": "NextOccurrence adds interval * 86400000 milliseconds.",
        "weekly": "NextOccurrence adds interval * 7 * 86400000 milliseconds; source weekday is preserved.",
        "interval": "NextOccurrence rejects intervals outside 1..365.",
        "weekdays": "Advance one local calendar day repeatedly and count weekdays; weekends are skipped.",
        "monthly": "Advance interval months from the current instance date and clamp that current day to the destination month end.",
        "due": "NextInstance starts after the stored dueAt; scheduled tasks use schedule.endAt as dueAt; exact local midnight uses dueAt - 1ms then restores midnight.",
        "exceptions": "No exception map or skip/done occurrence state exists in the referenced Lume recurrence model.",
        "anchor": "The stored TaskView is the source row; generated rows are marked projected, without an is_anchor field.",
        "ordering": "ProjectOccurrences advances chronologically per task; ProjectOccurrencesForDays sorts and de-duplicates requested days before walking.",
    },
    "contract_differences": [
        "The .17 oracle includes the rule start occurrence and marks it is_anchor=true; Lume NextInstance/ProjectOccurrences returns later projected rows.",
        "The .17 monthly rule keeps an immutable start-day anchor (31 returns to 31 after February); Lume chains the clamped current instance (31 can become 29 or 28 permanently in the following month).",
        "The .17 Weekdays rule has no interval and starts on the first weekday on or after start; Lume accepts interval 1..365 and computes the next occurrence after dueAt.",
        "The .17 sidecar adds date-keyed Done/Skip exceptions and filters Skip; Lume recurrence has no equivalent metadata.",
        "The .17 projection supplies stable occurrence_id and is_anchor fields and sorts ties by occurrence_id across rules; those fields are absent from the Lume recurrence API.",
        "The .17 oracle is date-only. Lume daily/weekly fixed-millisecond behavior and local-time round-trip/DST gap handling require a time port and are not claimed here.",
    ],
}


def _read_records(text: str) -> list[Mapping[str, Any]]:
    stripped = text.strip()
    if not stripped:
        return []
    try:
        whole = json.loads(stripped)
    except json.JSONDecodeError:
        records: list[Mapping[str, Any]] = []
        for line_number, line in enumerate(text.splitlines(), 1):
            if not line.strip():
                continue
            try:
                value = json.loads(line)
            except json.JSONDecodeError as error:
                raise OracleInputError(f"input line {line_number}: invalid JSON: {error.msg}") from error
            if not isinstance(value, Mapping):
                raise OracleInputError(f"input line {line_number}: expected a JSON object")
            records.append(value)
        return records
    if isinstance(whole, Mapping):
        return [whole]
    if isinstance(whole, list) and all(isinstance(item, Mapping) for item in whole):
        return whole
    raise OracleInputError("input: expected one object, an object-per-line JSONL stream, or an array of objects")


def _run(args: argparse.Namespace) -> int:
    if args.source_audit:
        print(json.dumps(SOURCE_AUDIT, ensure_ascii=False, sort_keys=True, indent=2))
        return 0
    input_text = sys.stdin.read() if args.input == "-" else Path(args.input).read_text(encoding="utf-8")
    try:
        records = _read_records(input_text)
    except (OSError, OracleInputError) as error:
        print(f"series recurrence oracle: {error}", file=sys.stderr)
        return 2
    output: list[dict[str, Any]] = []
    errors = 0
    mismatches = 0
    for index, record in enumerate(records):
        try:
            evaluated = evaluate_case(record, index)
            if evaluated.get("match") is False:
                mismatches += 1
        except (OracleInputError, TypeError, KeyError) as error:
            errors += 1
            evaluated = {"case": record.get("case", index), "error": str(error)}
        output.append(evaluated)
    rendered = "".join(json.dumps(item, ensure_ascii=False, sort_keys=True) + "\n" for item in output)
    if args.output == "-":
        sys.stdout.write(rendered)
    else:
        Path(args.output).write_text(rendered, encoding="utf-8", newline="\n")
    if errors:
        return 2
    if mismatches and args.fail_on_mismatch:
        return 1
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compute and optionally compare .17 task-series occurrences from deterministic JSON/JSONL fixtures."
    )
    parser.add_argument("--input", "-i", default="-", help="JSON/JSONL input path, or - for stdin")
    parser.add_argument("--output", "-o", default="-", help="JSONL report path, or - for stdout")
    parser.add_argument("--fail-on-mismatch", action="store_true", help="exit 1 when an observed export differs")
    parser.add_argument("--source-audit", action="store_true", help="print the parsed Lume policy and known contract differences")
    args = parser.parse_args(argv)
    return _run(args)


if __name__ == "__main__":
    raise SystemExit(main())
