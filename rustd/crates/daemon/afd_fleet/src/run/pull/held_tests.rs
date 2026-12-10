//! Unit tests for `RunService::let_go` release-failure logging and billing-hold release warnings.
#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the restriction set is for the daemon"
)]

use std::sync::Arc;

use af_core::test_util::trace::Capture;
use afd_billing::biller::{Account, Ask, Balance, Biller, Funds, ReserveAsk};

use super::Held;
use crate::run::affinity::{EVENT_ASSIGNMENT_RELEASE_FAILED, Fence};
use crate::run::test_dead;

/// A fault after the assignment reaches the caller as the fault, and the assignment
/// is still let go — here the release is refused too, so it is logged
/// under the fault's own code and the assignment lapses at its expiry instead.
#[tokio::test]
async fn should_raise_the_fault_and_log_a_release_the_datastore_refuses() {
    let log = Capture::install();
    // Installed, so the pass gets past the row the assignment carried and
    // reaches its first read after it, which a dead datastore refuses.
    let acquired = test_dead::acquired();
    let fleet = acquired.fleet_id.clone();

    let fault = test_dead::plane()
        .run_assigned_with(
            acquired,
            &test_dead::id(9),
            test_dead::AT,
            std::time::Instant::now(),
            &mut af_observability::verb_span::VerbClock::untimed(),
            &mut |_run, _metadata| (),
        )
        .await
        .expect_err("a read after the assignment with no datastore is a fault, not a decision");

    // The first read after the assignment is the credential plane's, because the
    // assignment carries the fleet row; whichever read it is, its fault is the
    // caller's, and the release below carries the same code.
    let line = log.only(EVENT_ASSIGNMENT_RELEASE_FAILED).fields;
    assert_eq!(
        line.get("fleet_id").map(String::as_str),
        Some(fleet.as_str())
    );
    assert_eq!(
        line.get("error_code").map(String::as_str),
        Some(fault.code().as_str()),
        "the refused release carries the same outage's code"
    );
}

#[tokio::test]
async fn let_go_logs_warning_when_hold_release_fails() {
    #[derive(Debug)]
    struct FailingSettleBiller;
    #[async_trait::async_trait]
    impl Biller for FailingSettleBiller {
        async fn check(&self, _: &Ask) -> afd_billing::Result<Funds> {
            Ok(Funds::Covered)
        }
        async fn balance(&self, _: &Account) -> afd_billing::Result<Balance> {
            Ok(Balance {
                balance: afd_billing::Nanos::ZERO,
                exhausted_at: None,
            })
        }
        async fn reserve(&self, _: &ReserveAsk) -> afd_billing::Result<Funds> {
            Ok(Funds::Covered)
        }
        async fn mark_attempt_settled(
            &self,
            _: &af_core::id::Uuid7,
            _: bool,
        ) -> afd_billing::Result<()> {
            Err(afd_billing::Error::from(
                afd_db::test_util::unreachable_db()
                    .acquire()
                    .await
                    .expect_err("dead db"),
            ))
        }
    }

    let log = Capture::install();
    let mut plane = test_dead::plane();
    plane.biller = Arc::new(FailingSettleBiller);
    let held = Held {
        lane_id: test_dead::id(1),
        fleet_id: test_dead::id(1),
        fence: Fence::from_i64(1),
        turn_id: test_dead::id(2),
        attempt_id: test_dead::id(3),
        hold_reserved: true,
    };
    assert!(!plane.let_go(&held).await);
    assert!(
        log.events()
            .iter()
            .any(|e| e.field("event") == Some("billing_hold_release_failed"))
    );
}
