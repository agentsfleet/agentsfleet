//! A replacement run never repeats an effect: the claim is keyed by the turn
//! and the call, so a run that takes a dead run's turn over and asks the call
//! that run already landed reads its stored answer, and nothing posts again.
//! An edit that sets state is the exception: a replacement's repeat applies.
//!
//! Marked `#[ignore]`; `make test-integration-rustd` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicU32, Ordering};

use afd_fleet::run::effect::Landing;
use afd_fleet::run::{Billed, RunService, Standing};

use crate::integration_effect_items::{ASKED, POSTED, asking, item, send, standing};
use crate::report_seed::{Held, held};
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
    send(
        &plane,
        &first,
        asking(held.fence.as_u64(), &landed, 3, ASKED),
        &posts,
    )
    .await;

    let (replacement, fence) = replacement(&held, &plane).await;
    // The replacement mints its own item and numbers its calls from one.
    let again = item();
    let repeated = asking(fence, &again, 1, ASKED);
    let answered = send(&plane, &replacement, repeated, &posts).await;

    assert_eq!(answered, POSTED, "the replacement read the stored answer");
    assert_eq!(
        posts.load(Ordering::SeqCst),
        1,
        "the destination saw one request"
    );

    // Past what the dead run asked, the same ask is the replacement's own.
    let beyond = item();
    let fresh = asking(fence, &beyond, 2, ASKED);
    send(&plane, &replacement, fresh, &posts).await;
    assert_eq!(
        posts.load(Ordering::SeqCst),
        2,
        "a new ask past the dead run's posts"
    );
    held.fixtures.cleanup().await;
}

/// The dead holder's turn, issued again to the spare runner: its standing
/// and fence.
async fn replacement(held: &Held, plane: &RunService) -> (Standing, u64) {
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
    let fence = reassigned.fence.as_u64();
    let standing = plane
        .standing(&held.spare, second.run_id.clone(), fence)
        .await
        .expect("the replacement stands");
    (standing, fence)
}

/// What a schedule edit pausing the schedule asks, as the handler names it.
const PAUSE: &str = r#"{"paused":true}"#;

// Value: protects=a replacement run's schedule edit applies again though a
// dead run of the turn made the same edit: the dead run may have undone it
// since (pause, unpause), so a replayed pause would leave the schedule
// running; fails_when=a once-per-call edit reads a dead run's answer;
// why_new=every effect replayed a dead run's same ask; seam=the effect claim
// over live Postgres, the second run issued by the real assignment.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_replacement_run_repeating_a_schedule_edit_applies_it_again() {
    let held = held().await;
    let plane = held.fixtures.plane();
    let first = standing(&held).await;
    let edits = AtomicU32::new(0);
    let paused = item();
    let mut pause = asking(held.fence.as_u64(), &paused, 1, PAUSE);
    pause.tool = "schedule_update";
    pause.landing = Landing::OncePerCall;
    send(&plane, &first, pause, &edits).await;

    let (replacement, fence) = replacement(&held, &plane).await;
    let again = item();
    let mut repeated = asking(fence, &again, 1, PAUSE);
    repeated.tool = "schedule_update";
    repeated.landing = Landing::OncePerCall;
    send(&plane, &replacement, repeated, &edits).await;
    assert_eq!(
        edits.load(Ordering::SeqCst),
        2,
        "the replacement's edit applied again"
    );

    // A retry of the replacement's own edit still reads its answer.
    send(&plane, &replacement, repeated, &edits).await;
    assert_eq!(edits.load(Ordering::SeqCst), 2, "a retry applies nothing");
    held.fixtures.cleanup().await;
}
