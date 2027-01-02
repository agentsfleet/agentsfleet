#!/usr/bin/env python3
"""Exercise the offline evidence checker at its command boundary."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECKER = Path(__file__).with_name("soak_evidence.py")


def run_record(run, fleet, start, end):
    return dict(run_id=run, fleet_id=fleet, turn_id="t-" + run, start_ms=start, end_ms=end)


class Evidence(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.harvest = {
            "summary": {"total_admitted": 3},
            "buckets": {"shell": {"admitted_total": 2}, "web": {"admitted_total": 1}},
            "sse": {"total": 3, "saw_terminal": 3, "errors": 0},
        }
        self.runs = [
            run_record("one", "private-a", 0, 60000),
            run_record("two", "private-a", 20000, 80000),
            run_record("three", "private-b", 0, 60000),
            run_record("four", "private-c", 60000, 70000),
        ]

    def journal(self, name, rows):
        path = self.root / name
        with path.open("w", encoding="utf-8") as output:
            for row in rows:
                print(json.dumps(row), file=output)
        return path

    def check(self, expected, observed=None, *, reuse_observed=False, omit=None, duration=100000):
        args = [sys.executable, CHECKER, self.journal("harvest", [self.harvest])]
        if observed is not None:
            runs = self.journal("runs", observed)
            assignments = [{key: row[key] for key in ("run_id", "turn_id", "fleet_id")}
                           for row in self.runs]
            issued = runs if reuse_observed else self.journal("issued", assignments)
            options = {"--runs": runs, "--issued": issued, "--duration-ms": str(duration)}
            for flag, value in options.items():
                if flag != omit:
                    args.extend([flag, value])
        result = subprocess.run(args, text=True, capture_output=True, check=False)
        self.assertNotIn("private-", result.stdout + result.stderr)
        self.assertEqual(result.returncode, expected, result.stderr or result.stdout)
        return json.loads(result.stdout) if result.stdout else {}

    def test_partial_summary_is_inconclusive(self):
        self.harvest["sse"]["errors"] = 1
        self.check(1)
        self.harvest["sse"]["errors"] = 0
        self.harvest["sse"].update(total=0, saw_terminal=0)
        self.check(1)
        self.harvest["sse"].update(total=3, saw_terminal=2)
        self.check(1)
        self.harvest["sse"]["saw_terminal"] = 3
        self.harvest["buckets"]["shell"]["admitted_total"] = 0
        self.harvest["buckets"]["web"]["admitted_total"] = 0
        self.harvest["summary"]["total_admitted"] = 0
        self.check(1)
        self.harvest["buckets"]["shell"]["admitted_total"] = 3
        self.harvest["summary"]["total_admitted"] = 174
        self.check(1)
        self.harvest["sse"].update(total=1007, saw_terminal=749)
        result = self.check(1)
        self.assertEqual(result["unclassified_admissions"], 171)
        self.assertEqual(result["streams_without_terminal"], 258)
        self.assertEqual(result["status"], "inconclusive")

    def test_duplicate_run_refused(self):
        self.check(2, self.runs + self.runs[:1])
        self.runs.append(self.runs[0])
        self.check(2, self.runs[:-1])

    def test_missing_or_wrong_attempt_refused(self):
        for flag in ("--runs", "--issued", "--duration-ms"):
            self.check(2, self.runs, omit=flag)
        self.check(2, self.runs, duration=0)
        self.check(2, self.runs, reuse_observed=True)
        self.check(2, self.runs[1:])
        self.check(2, [dict(self.runs[0], run_id=""), *self.runs[1:]])
        self.check(2, [dict(self.runs[0], turn_id="other"), *self.runs[1:]])

    def test_overlap_counts_each_fleet_once(self):
        result = self.check(0, list(reversed(self.runs)))
        self.assertEqual(result["occupancy_ms"], {"0": 20000, "1": 10000, "2": 70000})
        self.assertEqual(result["peak_fleets"], 2)
        for threshold in ("36", "40", "44"):
            self.assertEqual(result["longest_ms_at_least"].get(threshold), 0)
        self.assertEqual(result["p10_fleets"], 0)
        self.assertEqual(result["total_ms_at_least"]["2"], 70000)
        self.assertEqual(result["longest_ms_at_least"]["2"], 70000)
        self.assertEqual(result["longest_ms_at_least"]["12"], 0)

    def test_invalid_clock_and_counts_refused(self):
        self.check(2, [dict(self.runs[0], end_ms=0), *self.runs[1:]])
        self.check(2, [dict(self.runs[0], start_ms=-1), *self.runs[1:]])
        self.check(2, [dict(self.runs[0], end_ms=100001), *self.runs[1:]])
        self.harvest["sse"]["saw_terminal"] = 4
        self.check(2)
        self.harvest["sse"]["saw_terminal"] = True
        self.check(2)
        self.harvest["sse"]["saw_terminal"] = 3
        self.harvest["summary"]["total_admitted"] = 1
        self.check(2)
        self.harvest["buckets"] = {}
        self.check(2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
