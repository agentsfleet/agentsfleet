//! A run whose tenant processes met the sandbox's process cap is logged and
//! counted once; one that never met it says nothing.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a fixture that cannot be built is a broken test"
)]

use af_core::test_util::trace::Capture;
use afr_telemetry::testing::{Recorded, Tally, scoped};

use super::{EVENT_PIDS_LIMIT_HIT, EVENT_PIDS_UNREAD, count_pids_refused, pids_limit_hit};
use crate::test_support::{AGENT_GONE, FakeEngine, Parking};

#[tokio::test]
async fn a_run_whose_forks_were_refused_at_the_cap_is_logged_and_counted() {
    let capture = Capture::install();
    let (tally, recorded) = Tally::new();

    scoped(tally, async {
        pids_limit_hit("run-refused", 3, 512);
        pids_limit_hit("run-quiet", 0, 512);
    })
    .await;

    let hit = capture.only(EVENT_PIDS_LIMIT_HIT);
    assert_eq!(hit.field("run_id"), Some("run-refused"));
    assert_eq!(hit.field("refused"), Some("3"));
    assert_eq!(hit.field("pids_max"), Some("512"));
    assert_eq!(
        recorded.try_iter().collect::<Vec<_>>(),
        vec![Recorded::PidsLimitHit],
        "one count for the run that met the cap, none for the one that did not"
    );
}

/// A guest agent that cannot say how many forks it refused leaves the run
/// unmarked: the reason is logged for the operator and nothing is counted.
#[tokio::test]
async fn a_run_whose_refused_forks_cannot_be_read_logs_why_and_counts_nothing() {
    let capture = Capture::install();
    let (tally, recorded) = Tally::new();
    let engine = FakeEngine {
        parking: Parking::AgentUnproved,
        ..FakeEngine::default()
    };
    let sandbox = engine.sandbox().await.unwrap();

    scoped(
        tally,
        count_pids_refused(sandbox.as_ref(), "run-unread", 512),
    )
    .await;

    let unread = capture.only(EVENT_PIDS_UNREAD);
    assert_eq!(unread.field("run_id"), Some("run-unread"));
    assert!(
        unread
            .field("reason")
            .is_some_and(|reason| reason.contains(AGENT_GONE)),
        "{unread:?}"
    );
    assert_eq!(recorded.try_iter().count(), 0, "no run is counted");
}
