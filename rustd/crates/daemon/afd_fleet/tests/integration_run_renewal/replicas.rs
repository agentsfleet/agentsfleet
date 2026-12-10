//! Two daemon replicas meet one expired run: one re-admits, one submits late usage.

use super::{
    expiry::snapshot,
    fixture::Running,
    holders::{Outcome, assert_one_holder},
    replica::{Replica, expire, original},
};
use af_core::{error_code, id::Uuid7};
use std::time::Duration;

const DEADLOCK_BOUND: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
enum Late {
    Answered,
    Concurrent,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_two_replicas_expiry_reassignment_and_late_renewal_leave_one_holder() {
    for order in [Late::Answered, Late::Concurrent] {
        let finished = Box::pin(tokio::time::timeout(DEADLOCK_BOUND, scenario(order))).await;
        assert!(
            finished.is_ok(),
            "{order:?} deadlocked or starved past the bound"
        );
    }
}

async fn scenario(order: Late) {
    let running = Running::create().await;
    let replica = Replica::start().await;
    let (original_event, original_status) = original(&running).await;
    assert_eq!(original_status, afd_state::sql::RUN_STATUS_ACTIVE);
    expire(&running).await;
    let expired = snapshot(&running).await;
    let ((event, readmitted), late_usage) = Box::pin(race(order, &running, &replica)).await;
    let label = format!("{order:?}");
    let code = late_usage.expect_err("the late report is refused").code();
    assert!(
        code == error_code::RUN_LOST || code == error_code::RUN_STALE_FENCING_TOKEN,
        "{label}: unexpected refusal code {code}"
    );
    assert_eq!(
        event, original_event,
        "{label}: the same work is re-admitted"
    );
    assert_ne!(
        readmitted, running.run,
        "{label}: reassignment is a new run"
    );
    let outcome = Outcome {
        order: &label,
        original_event: &original_event,
        readmitted: &readmitted,
        expired,
    };
    assert_one_holder(&running, &replica, &outcome).await;
    replica.stop().await;
    running.cleanup().await;
}

async fn race(
    order: Late,
    running: &Running,
    replica: &Replica,
) -> ((Uuid7, Uuid7), afd_fleet::Result<Option<u32>>) {
    match order {
        Late::Answered => {
            let late = running.renew_from_old_request().await;
            assert!(late.is_err(), "{order:?}: expiry alone refuses it");
            (replica.readmit(running).await, late)
        }
        Late::Concurrent => {
            let (late, readmitted) =
                tokio::join!(running.renew_from_old_request(), replica.readmit(running));
            (readmitted, late)
        }
    }
}
