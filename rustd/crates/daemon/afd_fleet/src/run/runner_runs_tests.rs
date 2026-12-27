//! Each run is counted once, on its own runner, under how it ended; and no
//! statement keeps a tally of its own in Postgres.

use af_observability::test_util::Capture as Metrics;
use afd_db::test_util::mint_id;

use super::{acquired, expired, reported};

/// The family, as an operator's query names it.
const RUNS: &str = "agentsfleet_runner_runs_total";

/// Every outcome the family carries, as its label spells it.
const ACQUIRED: &str = "acquired";
const SUCCEEDED: &str = "succeeded";
const FAILED: &str = "failed";
const EXPIRED: &str = "expired";

/// The count one runner holds under one outcome.
///
/// Each test mints its own runner, and the capture reads cumulative totals,
/// so the count is this test's alone whatever else the binary records.
fn count(metrics: &Metrics, runner_id: &str, outcome: &str) -> u64 {
    metrics.sum(RUNS, &[("runner_id", runner_id), ("outcome", outcome)])
}

/// A run that succeeds, one that fails and one that expires each count once on
/// their runner, under their own outcome, and on no other runner.
#[test]
fn a_settled_run_counts_its_outcome_on_its_runner() {
    let metrics = Metrics::install();
    let (runner, bystander) = (mint_id(), mint_id());

    reported(&runner, true);
    reported(&runner, false);
    expired(&runner);

    let id = runner.as_str();
    assert_eq!(count(&metrics, id, SUCCEEDED), 1, "the clean finish");
    assert_eq!(count(&metrics, id, FAILED), 1, "the failed report");
    assert_eq!(count(&metrics, id, EXPIRED), 1, "the lapsed run");
    assert_eq!(
        count(&metrics, id, ACQUIRED),
        0,
        "ending a run acquires nothing"
    );
    for outcome in [ACQUIRED, SUCCEEDED, FAILED, EXPIRED] {
        assert_eq!(
            count(&metrics, bystander.as_str(), outcome),
            0,
            "a run counts on its own runner, never on another's ({outcome})"
        );
    }
}

/// An issued run counts acquired and no ending: it has not ended yet.
#[test]
fn an_issued_run_counts_acquired_and_no_ending() {
    let metrics = Metrics::install();
    let runner = mint_id();

    acquired(&runner);

    let id = runner.as_str();
    assert_eq!(count(&metrics, id, ACQUIRED), 1);
    for outcome in [SUCCEEDED, FAILED, EXPIRED] {
        assert_eq!(
            count(&metrics, id, outcome),
            0,
            "an issue is not an ending ({outcome})"
        );
    }
}
