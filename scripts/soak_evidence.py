#!/usr/bin/env python3
"""Reconcile an E.2 harvest and, optionally, independently issued and observed runs.

See .agents/skills/aft-readiness/reliability.md for window and field definitions.
Only aggregate numbers leave this process. A reconciled window alone cannot
establish sustained service, correctness, latency or spend.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path

TARGETS = (1, 2, 6, 10, 12, 16, 24, 32, 36, 40, 44, 48, 52)


def count(value: object) -> int:
    if type(value) is not int or value < 0:
        raise ValueError("invalid count")
    return value


def identifier(value: object) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError("invalid identifier")
    return value


@dataclass(frozen=True)
class Totals:
    admitted: int
    classified: int
    tails: int
    terminals: int
    errors: int

    @classmethod
    def read(cls, path: Path) -> Totals:
        with path.open(encoding="utf-8") as source:
            data = json.load(source)
        buckets = data["buckets"]
        if not isinstance(buckets, dict) or not buckets:
            raise ValueError("missing workload breakdown")
        streams = data["sse"]
        totals = cls(count(data["summary"]["total_admitted"]),
                     sum(count(row["admitted_total"]) for row in buckets.values()),
                     count(streams["total"]), count(streams["saw_terminal"]),
                     count(streams["errors"]))
        if totals.terminals > totals.tails or totals.classified > totals.admitted:
            raise ValueError("impossible totals")
        return totals

    def report(self) -> dict:
        gaps = self.admitted - self.classified
        missing = self.tails - self.terminals
        return {
            "admitted": self.admitted,
            "classified": self.classified,
            "unclassified_admissions": gaps,
            "streams": self.tails,
            "streams_without_terminal": missing,
            "stream_errors": self.errors,
            "status": "inconclusive" if gaps or missing or self.errors or not self.tails
                      or not self.admitted else "reconciled",
        }


@dataclass(frozen=True)
class Attempt:
    fleet: str
    turn: str


@dataclass(frozen=True)
class Interval:
    fleet: str
    start: int
    end: int


@dataclass(frozen=True)
class Record:
    run_id: str
    attempt: Attempt
    interval: Interval | None


def records(path: Path, duration: int | None = None):
    with path.open(encoding="utf-8") as source:
        for line in source:
            row = json.loads(line)
            attempt = Attempt(identifier(row["fleet_id"]), identifier(row["turn_id"]))
            span = None
            if duration is not None:
                start, end = count(row["start_ms"]), count(row["end_ms"])
                if not start < end <= duration:
                    raise ValueError("invalid interval")
                span = Interval(attempt.fleet, start, end)
            yield Record(identifier(row["run_id"]), attempt, span)


def intervals(issued: Path, runs: Path, duration: int) -> list[Interval]:
    if issued.samefile(runs):
        raise ValueError("independent assignment and observation files required")
    expected = {}
    for assignment in records(issued):
        if assignment.run_id in expected:
            raise ValueError("duplicate assignment")
        expected[assignment.run_id] = assignment.attempt
    observed = []
    for run in records(runs, duration):
        if expected.pop(run.run_id, None) != run.attempt or run.interval is None:
            raise ValueError("unexpected run")
        observed.append(run.interval)
    if expected or not observed:
        raise ValueError("incomplete observation")
    return observed


def overlap(spans: list[Interval], duration: int) -> dict:
    # Apply all changes at a timestamp together. A child can keep its fleet
    # active beyond the parent, and adjacent runs have no gap between them.
    edges = defaultdict(Counter)
    for span in spans:
        edges[span.start][span.fleet] += 1
        edges[span.end][span.fleet] -= 1
    edges[duration] = Counter()
    active = Counter()
    occupancy = Counter()
    streak = Counter()
    longest = dict.fromkeys(TARGETS, 0)
    previous = 0
    for at, deltas in sorted(edges.items()):
        elapsed = at - previous
        n = len(active)
        if elapsed:
            occupancy[n] += elapsed
            for target in TARGETS:
                streak[target] = streak[target] + elapsed if n >= target else 0
                longest[target] = max(longest[target], streak[target])
        for fleet, change in deltas.items():
            active[fleet] += change
            if not active[fleet]:
                del active[fleet]
        previous = at
    cumulative = 0
    for fleets, ms in sorted(occupancy.items()):
        cumulative += ms
        if cumulative * 10 >= duration:
            break
    return {
        "p10_fleets": fleets,
        "runs": len(spans),
        "window_ms": duration,
        "occupancy_ms": dict(occupancy),
        "peak_fleets": max(occupancy),
        "longest_ms_at_least": longest,
        "total_ms_at_least": {t: sum(ms for n, ms in occupancy.items() if n >= t)
                              for t in TARGETS},
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("harvest", type=Path)
    parser.add_argument("--issued", type=Path)
    parser.add_argument("--runs", type=Path)
    parser.add_argument("--duration-ms", type=int)
    args = parser.parse_args()
    try:
        report = Totals.read(args.harvest).report()
        if any(v is not None for v in (args.issued, args.runs, args.duration_ms)):
            if not args.issued or not args.runs or not count(args.duration_ms):
                raise ValueError("all three window options are required")
            spans = intervals(args.issued, args.runs, args.duration_ms)
            report.update(overlap(spans, args.duration_ms))
    except (OSError, KeyError, TypeError, ValueError):
        # The offending line, identifier or path may contain private data.
        print("Invalid or incomplete evidence. Check counts, attempt IDs and window bounds.",
              file=sys.stderr)
        return 2
    print(json.dumps(report, sort_keys=True))
    return 0 if report["status"] == "reconciled" else 1


if __name__ == "__main__":
    sys.exit(main())
