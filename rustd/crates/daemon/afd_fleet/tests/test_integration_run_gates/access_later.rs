//! A restriction and a waiting card, each as the fleet's next run sees them.

use super::access::{Live, SENTRY, answer, holds_sentry, raised};
use super::*;

use afd_approval::Decision;
use serde_json::Value;

// Value: protects=adding a restriction reaches both a live run's mint and the
// fleet's next run; seam=`AccessRestrictions::restrict`, a delivery and the
// mint verb over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restriction_leaves_the_next_run_without_the_secret() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let gate = raised(&fixtures, &live).await;
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    fixtures.connect_github(&live.workspace).await;
    let run = live
        .payload
        .get("run_id")
        .and_then(Value::as_str)
        .expect("the live run");
    let before = mint_code(&fixtures, &live, run).await;

    for name in [SENTRY, crate::grants::GITHUB] {
        fixtures.restrict_vault(&live.ready.fleet, name).await;
    }
    let after = mint_code(&fixtures, &live, run).await;
    let next = live
        .next(&fixtures)
        .await
        .expect("the fleet's next head is delivered");

    assert_ne!(
        before,
        Some(af_core::error_code::ACCESS_RESTRICTED),
        "unrestricted, github walks past the restriction gate"
    );
    assert_eq!(after, Some(af_core::error_code::ACCESS_RESTRICTED));
    assert_eq!(holds_sentry(&next), (false, false));
    fixtures.cleanup().await;
}

/// The code a GitHub mint under `run` is refused with, if any.
async fn mint_code(
    fixtures: &Fixtures,
    live: &Live,
    run: &str,
) -> Option<af_core::error_code::ErrorCode> {
    fixtures
        .plane()
        .mint(
            &live.ready.runner,
            &crate::requests::mint(run, live.fencing_token(), crate::grants::GITHUB),
            fixtures.enrolled_at(),
        )
        .await
        .err()
        .map(|refused| refused.code())
}

// Value: protects=a card open for one turn holds none of the fleet's later
// turns; fails_when=a waiting request parks the fleet's queue; seam=the gate
// chain over live Postgres, a second message queued behind the asking turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_turn_after_a_waiting_request_runs() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    raised(&fixtures, &live).await;
    let later = crate::queue::enqueue(
        &fixtures.database,
        &live.ready.fleet,
        &live.workspace,
        ACTOR,
        EVENT_TYPE_CHAT,
        REQUEST_JSON,
        fixtures.enrolled_at(),
    )
    .await;

    let next = live
        .next(&fixtures)
        .await
        .expect("the later turn is delivered");

    assert_eq!(
        next.pointer("/event/turn_id").and_then(Value::as_str),
        Some(later.as_str())
    );
    fixtures.cleanup().await;
}
