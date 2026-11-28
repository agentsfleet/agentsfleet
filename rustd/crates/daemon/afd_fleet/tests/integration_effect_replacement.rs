//! A replacement run never repeats an effect: the claim is keyed by the turn
//! and the call, so a run that takes a dead run's turn over and asks the call
//! that run already landed reads its stored answer, and nothing posts again.
//!
//! Marked `#[ignore]`; `make test-integration-rustd` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicU32, Ordering};

use afd_fleet::run::{Billed, Standing};

use crate::integration_effect_items::{ASKED, POSTED, asking, item, send, standing};
use crate::report_seed::held;
use crate::rows::{LAPSE, Row};
use crate::seed::{MODEL, POSTURE, PROVIDER};

// Value: protects=a replacement run asking a dead run's call reads its answer
// and the destination sees one request; fails_when=the claim is keyed by run,
// so the replacement's call posts again; why_new=claims were keyed by
// (run, call number), which no replacement shares; seam=the effect claim over
// live Postgres, the second run issued by the real assignment.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_replacement_run_reads_the_dead_runs_receipt_and_posts_nothing() {
    let held = held().await;
    let plane = held.fixtures.plane();
    let first = standing(&held).await;
    let posts = AtomicU32::new(0);
    let landed = item();
    let fence = held.fence.as_u64();
    send(&plane, &first, asking(fence, &landed, 3, ASKED), &posts).await;

    held.fixtures
        .age(Row::Thread(&held.fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = crate::seed::select_fleet(&held.runs, &held.spare, &held.fleet)
        .await
        .expect("a lapsed assignment is winnable");
    let second = held
        .runs
        .issue(
            &held.spare,
            &reassigned,
            Billed {
                tenant_id: &held.tenant,
                posture: POSTURE,
                provider: PROVIDER,
                model: MODEL,
            },
            held.fixtures.enrolled_at(),
        )
        .await
        .expect("the reassigned run row must be written")
        .expect("the assignment is still held");
    let replacement: Standing = plane
        .standing(
            &held.spare,
            second.run_id.clone(),
            reassigned.fence.as_u64(),
        )
        .await
        .expect("the replacement stands");

    // The replacement mints its own item and numbers its calls from one.
    let again = item();
    let repeated = asking(reassigned.fence.as_u64(), &again, 1, ASKED);
    let answered = send(&plane, &replacement, repeated, &posts).await;

    assert_eq!(answered, POSTED, "the replacement read the stored answer");
    assert_eq!(
        posts.load(Ordering::SeqCst),
        1,
        "the destination saw one request"
    );

    // Past what the dead run asked, the same ask is the replacement's own.
    let beyond = item();
    let fresh = asking(reassigned.fence.as_u64(), &beyond, 2, ASKED);
    send(&plane, &replacement, fresh, &posts).await;
    assert_eq!(
        posts.load(Ordering::SeqCst),
        2,
        "a new ask past the dead run's posts"
    );
    held.fixtures.cleanup().await;
}
