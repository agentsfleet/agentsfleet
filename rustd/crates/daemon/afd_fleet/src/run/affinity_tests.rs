//! The assignment's token and its reading of a parked thread, without a datastore.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the restriction set is for the daemon"
)]
use af_core::id::ENTROPY_LEN;

use super::*;

/// The assignment's instant, and a park that is live at it.
const NOW: Timestamp = Timestamp::constant(1_767_225_600, 0);

/// A runner, distinct per `seed`.
fn runner(seed: u8) -> Uuid7 {
    Uuid7::encode(NOW, [seed; ENTROPY_LEN]).expect("a fixed instant encodes")
}

/// Who `winner` won a thread from, the thread last run by `keeper`.
fn won(parked: bool, keeper: &Uuid7, winner: &Uuid7) -> Option<ParkedAssignment> {
    parked_assignment(parked, Some(keeper.as_str()), winner)
}

/// A live park is the keeper's to resume, and another runner's win over it
/// is counted as one.
#[test]
fn test_an_assignment_on_a_live_park_counts_by_who_won() {
    let (keeper, other) = (runner(1), runner(2));

    assert_eq!(won(true, &keeper, &keeper), Some(ParkedAssignment::Keeper));
    assert_eq!(
        won(true, &keeper, &other),
        Some(ParkedAssignment::OtherAfterLapse)
    );
}

/// A park at or past its deadline binds nobody at the assignment's predicate,
/// so it is no park here either: nobody resumes it and nothing counts.
#[test]
fn test_a_lapsed_or_absent_park_is_no_park() {
    let (keeper, other) = (runner(1), runner(2));

    assert_eq!(won(false, &keeper, &keeper), None);
    assert_eq!(won(false, &keeper, &other), None);
}

/// A release the datastore refused leaves the assignment to lapse, and its warning
/// carries the code as `error_code` and the failure's sentence as `reason`.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn an_unreleased_assignment_reason_carries_no_code_prefix() {
    use crate::run::test_dead;

    let log = af_core::test_util::trace::Capture::install();
    test_dead::runs()
        .let_go(&test_dead::id(1), Fence::from_i64(3))
        .await;

    let line = log.only(EVENT_ASSIGNMENT_RELEASE_FAILED);
    let reason = line.field("reason").unwrap_or_default();
    assert!(
        line.field("error_code")
            .is_some_and(|code| !code.is_empty())
    );
    assert!(
        !reason.is_empty() && !reason.contains("[UZ-"),
        "the code is the line's `error_code`, never the reason's prefix: {reason}"
    );
}
