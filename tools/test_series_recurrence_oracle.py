import json
import sys
import unittest
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from series_recurrence_oracle import (  # noqa: E402
    OracleInputError,
    SOURCE_AUDIT,
    compare_rows,
    evaluate_case,
    lume_next_date,
    oracle_case,
    parse_date,
)


def case(rule, first, through, actual=None, name="case"):
    value = {"case": name, "rule": rule, "window": {"from": first, "through": through}}
    if actual is not None:
        value["actual"] = actual
    return value


class SeriesRecurrenceOracleTests(unittest.TestCase):
    def test_date_boundaries_and_gregorian_centuries(self):
        self.assertEqual(parse_date("0001-01-01"), date(1, 1, 1))
        self.assertEqual(parse_date("9999-12-31"), date(9999, 12, 31))
        self.assertEqual(oracle_case(case({"source_id": "century", "start": "1900-02-28", "frequency": "daily"}, "1900-02-28", "1900-03-01")), [
            {"date": "1900-02-28", "occurrence_id": "century/1900-02-28", "is_anchor": True, "state": "pending"},
            {"date": "1900-03-01", "occurrence_id": "century/1900-03-01", "is_anchor": False, "state": "pending"},
        ])
        self.assertEqual(len(oracle_case(case({"source_id": "leap", "start": "2000-02-29", "frequency": "monthly"}, "2000-02-29", "2001-02-28"))), 13)
        with self.assertRaises(OracleInputError):
            parse_date("1900-02-29")

    def test_daily_first_interval_and_inclusive_end(self):
        rows = oracle_case(case({"source_id": "daily", "start": "2024-02-28", "end": "2024-03-05", "frequency": {"kind": "daily", "interval_days": 2}}, "2024-02-27", "2024-03-05"))
        self.assertEqual([row["date"] for row in rows], ["2024-02-28", "2024-03-01", "2024-03-03", "2024-03-05"])
        self.assertTrue(rows[0]["is_anchor"])

    def test_weekdays_starting_on_weekend(self):
        rows = oracle_case(case({"source_id": "work", "start": "2026-12-12", "frequency": "weekdays"}, "2026-12-12", "2026-12-16"))
        self.assertEqual([row["date"] for row in rows], ["2026-12-14", "2026-12-15", "2026-12-16"])
        self.assertFalse(rows[0]["is_anchor"])
        with self.assertRaises(OracleInputError):
            oracle_case(case({"source_id": "work", "start": "2026-12-11", "frequency": {"kind": "weekdays", "interval": 2}}, "2026-12-11", "2026-12-16"))

    def test_weekly_uses_start_week_and_keeps_start_weekday(self):
        rows = oracle_case(case({"source_id": "weekly", "start": "2026-12-09", "frequency": {"kind": "weekly", "interval_weeks": 2}}, "2026-12-07", "2026-12-26"))
        self.assertEqual([row["date"] for row in rows], ["2026-12-09", "2026-12-23"])
        self.assertTrue(rows[0]["is_anchor"])

    def test_monthly_immutable_anchor_clamps_and_returns(self):
        rows = oracle_case(case({"source_id": "monthly-31", "start": "2024-01-31", "frequency": "monthly"}, "2024-01-01", "2024-04-30"))
        self.assertEqual([row["date"] for row in rows], ["2024-01-31", "2024-02-29", "2024-03-31", "2024-04-30"])
        rows_1900 = oracle_case(case({"source_id": "monthly-29", "start": "1900-02-28", "frequency": "monthly"}, "1900-02-28", "1900-04-30"))
        self.assertEqual([row["date"] for row in rows_1900], ["1900-02-28", "1900-03-28", "1900-04-28"])

    def test_date_max_is_inclusive_for_monthly_and_weekdays(self):
        last = "9999-12-31"
        monthly = oracle_case(case({"source_id": "max-month", "start": last, "frequency": "monthly"}, last, last))
        weekdays = oracle_case(case({"source_id": "max-weekday", "start": last, "frequency": "weekdays"}, last, last))
        self.assertEqual(monthly, [{
            "date": last,
            "occurrence_id": f"max-month/{last}",
            "is_anchor": True,
            "state": "pending",
        }])
        # 9999-12-31 is a Friday in the proleptic Gregorian calendar.
        self.assertEqual(weekdays[0]["date"], last)
        self.assertTrue(weekdays[0]["is_anchor"])
        self.assertEqual(len(weekdays), 1)

    def test_exception_skip_done_and_anchor(self):
        rule = {"source_id": "exceptions", "start": "2024-03-01", "end": "2024-03-03", "frequency": "daily", "exceptions": {"2024-03-01": "done", "2024-03-02": "skip"}}
        rows = oracle_case(case(rule, "2024-03-01", "2024-03-03"))
        self.assertEqual([row["date"] for row in rows], ["2024-03-01", "2024-03-03"])
        self.assertEqual(rows[0]["state"], "done")
        self.assertTrue(rows[0]["is_anchor"])

    def test_multiple_rules_sort_by_date_then_occurrence_id(self):
        record = {"case": "sort", "rules": [
            {"source_id": "z", "start": "2024-01-01", "frequency": "daily"},
            {"source_id": "a", "start": "2024-01-01", "frequency": "daily"},
        ], "window": {"from": "2024-01-01", "through": "2024-01-01"}}
        rows = oracle_case(record)
        self.assertEqual([row["occurrence_id"] for row in rows], ["a/2024-01-01", "z/2024-01-01"])

    def test_observed_date_only_and_full_rows(self):
        record = case({"source_id": "same", "start": "2024-01-01", "frequency": "daily"}, "2024-01-01", "2024-01-02", ["2024-01-01", "2024-01-02"])
        evaluated = evaluate_case(record)
        self.assertTrue(evaluated["match"])
        full = evaluate_case(case({"source_id": "same", "start": "2024-01-01", "frequency": "daily"}, "2024-01-01", "2024-01-01", [{"date": "2024-01-01", "occurrence_id": "wrong", "is_anchor": True, "state": "pending"}]))
        self.assertFalse(full["match"])
        self.assertEqual(full["differences"][0]["field"], "occurrence_id")

    def test_source_policy_is_explicitly_distinct(self):
        self.assertEqual(lume_next_date("2024-01-31", "monthly"), date(2024, 2, 29))
        self.assertEqual(lume_next_date("2024-02-29", "monthly"), date(2024, 3, 29))
        self.assertEqual(lume_next_date("2026-12-12", "weekdays"), date(2026, 12, 14))
        self.assertEqual(SOURCE_AUDIT["runtime_upstream"], "not_run")
        self.assertIn("immutable start-day", " ".join(SOURCE_AUDIT["contract_differences"]))

    def test_malformed_inputs_and_comparison(self):
        with self.assertRaises(OracleInputError):
            oracle_case(case({"source_id": "bad", "start": "2024-01-01", "frequency": "unknown"}, "2024-01-01", "2024-01-01"))
        with self.assertRaises(OracleInputError):
            oracle_case(case({"source_id": "bad", "start": "2024-01-02", "end": "2024-01-01", "frequency": "daily"}, "2024-01-01", "2024-01-01"))
        self.assertEqual(compare_rows([{"date": "2024-01-01"}], ["2024-01-01"]), [])
        self.assertEqual(compare_rows([{"date": "2024-01-01"}], ["2024-01-02"])[0]["field"], "date")

    def test_jsonl_shape_is_serializable(self):
        record = case({"source_id": "json", "start": "2024-01-01", "frequency": "daily"}, "2024-01-01", "2024-01-01")
        self.assertEqual(json.loads(json.dumps(evaluate_case(record)))["oracle"][0]["date"], "2024-01-01")


if __name__ == "__main__":
    unittest.main()
