//! How the runner's families are kept: as running totals, in buckets that
//! reach the longest wait.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use af_observability::metrics::registry::{Kind, Temporality};

use super::registry;

/// Grafana takes only running totals, so every runner family sends one itself
/// and no collector has to make it.
#[test]
fn every_runner_family_sends_its_running_total() {
    let registry = registry().expect("the runner census reads");
    for family in registry
        .families()
        .filter(|family| family.kind != Kind::Gauge)
    {
        assert_eq!(
            family.temporality,
            Some(Temporality::Cumulative),
            "{}",
            family.name
        );
    }
}

/// A goal check may take 300 seconds, and a slow one lands in a bucket of its
/// own rather than past the last.
#[test]
fn a_slow_goal_check_lands_inside_the_buckets() {
    let registry = registry().expect("the runner census reads");
    let decision = registry
        .family("agentsfleet_runner_decision_duration_seconds")
        .expect("the family is declared");
    assert_eq!(decision.bounds.last(), Some(&300.0));
}
