//! The verdict a host that has not reported reads.
//!
//! Pure, so it runs with no datastore, no clock and no runtime.
//! That is the property the split exists for — the heartbeat only orchestrates
//! reads and writes around this function, so this is where the decision is
//! proven and the integration lane proves only that the right rows were written
//! with it.
use afd_runner::Verdict;
use afd_runner::reconcile::{REASON_NO_CAPABILITY_REPORT, reconcile};

/// The reason a verdict carries, or a sentence saying it carried none.
fn reason_of(verdict: Verdict) -> &'static str {
    verdict.reason().unwrap_or("<healthy>")
}

/// A cage tier that has never reported is degraded, not optimistically healthy.
///
/// This is the fail-CLOSED window: between minting a token and the host's first
/// beat there is no evidence, and a daemon that assumed the best would hand out
/// runs to a host that cannot cage them.
#[test]
fn test_a_cage_tier_with_no_report_is_degraded() {
    let verdict = reconcile(None);

    assert_eq!(reason_of(verdict), REASON_NO_CAPABILITY_REPORT);
}
