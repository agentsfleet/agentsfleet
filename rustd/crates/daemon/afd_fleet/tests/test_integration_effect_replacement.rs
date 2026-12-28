//! A replacement run never repeats an effect: the claim is keyed by the turn
//! and the call, so a run that takes a dead run's turn over and asks the call
//! that run already landed reads its stored answer, and nothing posts again.
//! An edit that sets state is the exception: a replacement's repeat applies.
//!
//! Named `test_integration_*`; `make test-integration` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicU32, Ordering};

use afd_fleet::run::effect::Landing;
use afd_fleet::run::{Billed, RunService, Standing};

use crate::report_seed::{Held, held};
use crate::rows::{LAPSE, Row};
use crate::seed::{MODEL, POSTURE, PROVIDER};
use crate::test_integration_effect_items::{ASKED, POSTED, asking, item, send, standing};

// Value: protects=a replacement run asking a dead run's call reads its answer
// and the destination sees one request; fails_when=the claim is keyed by run,
// so the replacement's call posts again; why_new=claims were keyed by
// (run, call number), which no replacement shares; seam=the effect claim over
// live Postgres, the second run issued by the real assignment.
#[tokio::test]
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

/// Proves `OncePerTurn` `replayed_effect` and `claim_effect` fold their two
/// lookups into `select_effect_replay.sql` (`2 -> 1` replay SQL each), while
/// `OncePerCall` runs only `select_item_output.sql` and a replacement run's
/// `replayed_effect` materializes the dead run's receipt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_once_per_turn_effect_replay_and_claim_fold_sql_round_trips() {
    use afd_db::config::DbRole;
    use afd_db::test_util::statements;

    let fixtures = crate::support::Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let held = crate::report_seed::held_in(fixtures).await;
    let plane = held.fixtures.plane();
    let first = standing(&held).await;

    assert_once_per_turn_costs(&held, &owner, &plane, &first).await;
    assert_once_per_call_and_replacement_replay(&held, &owner, &plane, &first).await;

    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn assert_once_per_turn_costs(
    held: &Held,
    owner: &afd_db::Db,
    plane: &RunService,
    first: &Standing,
) {
    use afd_db::test_util::statements::Window;
    use afd_fleet::run::effect::Claim;
    use serde_json::json;

    let one = item();
    let effect = asking(held.fence.as_u64(), &one, 1, ASKED);

    // Fresh OncePerTurn replayed_effect: 2 -> 1 SQL RT, 1 acquire.
    let acq = held.fixtures.database.acquires();
    let window = Window::open(owner).await;
    let miss = plane
        .replayed_effect(first, effect)
        .await
        .expect("fresh replay check");
    let ran = window.close().await;
    assert_eq!(miss, None);
    assert_eq!(held.fixtures.database.acquires() - acq, 1);
    assert_eq!((ran.total(), ran.calls_containing("loops.items")), (1, 1));

    // Fresh OncePerTurn claim_effect: LOCK_ITEM + 1 replay query (3 -> 2 SQL RTs).
    let acq = held.fixtures.database.acquires();
    let window = Window::open(owner).await;
    let claimed = plane
        .claim_effect(first, effect)
        .await
        .expect("fresh claim");
    let ran = window.close().await;
    assert_eq!(held.fixtures.database.acquires() - acq, 1);
    assert_eq!(ran.total(), 2, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("pg_advisory_xact_lock"), 1);
    assert_eq!(ran.calls_containing("loops.items"), 1);
    let fresh_claim = match claimed {
        Claim::Fresh(claim) => Some(claim),
        Claim::Done(_) => None,
    }
    .expect("expected fresh claim");
    fresh_claim
        .record(&json!({"text": "working on it"}), POSTED)
        .await
        .expect("record landed item");

    // Same-run retry replayed_effect: 1 SQL RT, 1 acquire.
    let acq = held.fixtures.database.acquires();
    let window = Window::open(owner).await;
    let hit = plane
        .replayed_effect(first, effect)
        .await
        .expect("same-run replay");
    let ran = window.close().await;
    assert_eq!(hit.as_deref(), Some(POSTED));
    assert_eq!(held.fixtures.database.acquires() - acq, 1);
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
}

async fn assert_once_per_call_and_replacement_replay(
    held: &Held,
    owner: &afd_db::Db,
    plane: &RunService,
    first: &Standing,
) {
    use afd_db::test_util::statements::Window;

    // OncePerCall replayed_effect uses select_item_output.sql alone (no idempotency_key scan).
    let call_item = item();
    let mut once_per_call = asking(held.fence.as_u64(), &call_item, 2, PAUSE);
    once_per_call.tool = "schedule_update";
    once_per_call.landing = Landing::OncePerCall;
    let window = Window::open(owner).await;
    assert_eq!(
        plane
            .replayed_effect(first, once_per_call)
            .await
            .expect("once_per_call miss"),
        None
    );
    let ran = window.close().await;
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
    assert_eq!(ran.calls_containing("idempotency_key"), 0);

    // Dead-run replacement replayed_effect copies the landed answer via claim_effect.
    let (next_standing, next_fence) = replacement(held, plane).await;
    let again = item();
    let repeated = asking(next_fence, &again, 1, ASKED);
    let replayed = plane
        .replayed_effect(&next_standing, repeated)
        .await
        .expect("replacement replay");
    assert_eq!(replayed.as_deref(), Some(POSTED));
}
