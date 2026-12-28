//! Exhaustion, non-pool biller, missing-turn, cancellation, and invalid-posture
//! proofs for mid-run usage reporting.

use std::sync::Arc;

use af_core::error_code;
use afd_billing::Nanos;
use afd_billing::biller::RecordingBiller;
use afd_db::test_util::mint_id;
use afd_fleet::run::RunService;

use super::{count_model_lines, line};
use crate::report_seed::{DEEP_POOL, held as seed_held};

async fn assert_missing_turn_cancelled_and_corrupt_posture() {
    let second = seed_held().await;
    let plane = second.fixtures.plane();
    let run_id = &second.issued.run_id;
    let fence = second.fence.as_u64();
    let seq0 = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(0, second.now)],
            second.now,
        )
        .await
        .expect("seed seq 0 before deleting turn");
    assert_eq!(seq0, Some(0));

    sqlx::query("DELETE FROM loops.active_turns WHERE id = $1")
        .bind(&second.turn_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("delete active turn to exercise turn_exists=false");
    let no_turn = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(1, second.now)],
            second.now,
        )
        .await
        .expect("missing turn still returns existing recorded_through");
    assert_eq!(no_turn, Some(0));

    sqlx::query("UPDATE loops.runs SET cancel_requested_at = clock_timestamp() WHERE id = $1")
        .bind(run_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark run cancelled");
    let cancelled_empty = plane
        .record_usage_report(&second.runner, run_id, fence, &[], second.now)
        .await
        .expect_err("cancelled run refuses empty report");
    assert_eq!(cancelled_empty.code(), error_code::RUN_CANCELLED);

    sqlx::query("UPDATE loops.runs SET posture = 'bogus' WHERE id = $1")
        .bind(run_id)
        .execute(&mut *second.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("corrupt posture");
    let corrupt = plane
        .record_usage_report(
            &second.runner,
            run_id,
            fence,
            &[line(2, second.now)],
            second.now,
        )
        .await
        .expect_err("corrupt posture refused");
    assert_eq!(corrupt.code(), error_code::INTERNAL_DB_QUERY);

    drop(plane);
    second.fixtures.cleanup().await;
}

// Value: protects=usage lines commit before wallet exhaustion or loss refusals,
// non-pool billers drop the held connection cleanly before checking funds,
// missing turns fall back to read_recorded_through_on, and bad run/posture
// inputs roll back cleanly; seam=RunService::record_usage_report against live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_commits_before_exhaustion_and_handles_edge_paths() {
    let first = seed_held().await;
    let plane = first.fixtures.plane();
    let run_id = &first.issued.run_id;
    let fence = first.fence.as_u64();

    let unknown = plane
        .record_usage_report(&mint_id(), run_id, fence, &[line(0, first.now)], first.now)
        .await
        .expect_err("unknown runner with lines");
    assert_eq!(unknown.code(), error_code::RUN_NOT_FOUND);

    let recording = Arc::new(RecordingBiller::new());
    recording.fund(&first.tenant, Nanos::from_i64(DEEP_POOL));
    let non_pool_plane = RunService {
        biller: recording,
        ..first.fixtures.plane()
    };
    let via_recording = non_pool_plane
        .record_usage_report(
            &first.runner,
            run_id,
            fence,
            &[line(0, first.now)],
            first.now,
        )
        .await
        .expect("non-pool biller records seq 0");
    assert_eq!(via_recording, Some(0));

    first.fixtures.seed_wallet(&first.tenant, 0).await;
    let exhausted = plane
        .record_usage_report(
            &first.runner,
            run_id,
            fence,
            &[line(1, first.now)],
            first.now,
        )
        .await
        .expect_err("zero wallet refuses continuation");
    assert_eq!(exhausted.code(), error_code::RUN_RENEWAL_NO_CREDITS);
    assert_eq!(count_model_lines(&first.fixtures.database, run_id).await, 2);

    let post_exhaustion = plane
        .record_usage_report(&first.runner, run_id, fence, &[], first.now)
        .await
        .expect_err("exhaustion kills the lane tree");
    assert_eq!(post_exhaustion.code(), error_code::RUN_STALE_FENCING_TOKEN);

    assert_missing_turn_cancelled_and_corrupt_posture().await;

    let third = seed_held().await;
    let third_plane = third.fixtures.plane();
    sqlx::query("UPDATE loops.runs SET status = 'completed' WHERE id = $1")
        .bind(&third.issued.run_id)
        .execute(&mut *third.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("mark run completed");
    let lost_with_lines = third_plane
        .record_usage_report(
            &third.runner,
            &third.issued.run_id,
            third.fence.as_u64(),
            &[line(0, third.now)],
            third.now,
        )
        .await
        .expect_err("completed run refuses continuation");
    assert_eq!(lost_with_lines.code(), error_code::RUN_LOST);
    assert_eq!(
        count_model_lines(&third.fixtures.database, &third.issued.run_id).await,
        1
    );

    drop(non_pool_plane);
    drop(plane);
    first.fixtures.cleanup().await;
    drop(third_plane);
    third.fixtures.cleanup().await;
}
