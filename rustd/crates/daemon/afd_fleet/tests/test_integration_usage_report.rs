//! Mid-run model usage reporting (`Up::UsageReport`): idempotent sequence
//! cursor, fencing checks, cancellation/loss verdicts, and zero updates to
//! `loops.runs` or `loops.threads`.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{clock, error_code};
use af_wire::usage::RequestUsage;

use crate::report_seed::held;

const fn line(seq: u32, at: jiff::Timestamp) -> RequestUsage {
    RequestUsage {
        seq,
        at,
        input_tokens: 400,
        cached_input_tokens: 50,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 100,
    }
}

#[tokio::test]
async fn test_integration_usage_report_is_idempotent_fenced_and_never_updates_run_rows() {
    let held = held().await;
    let plane = held.fixtures.plane();
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    let (run_xmin_before, thread_xmin_before): (String, String) = sqlx::query_as(
        "SELECT l.xmin::text, s.xmin::text \
         FROM loops.runs l JOIN loops.threads s ON s.id = l.fleet_id \
         WHERE l.id = $1",
    )
    .bind(run_id)
    .fetch_one(&mut *held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("read initial xmins");

    let stale = plane
        .record_usage_report(
            &held.runner,
            run_id,
            fence + 1,
            &[line(0, held.now)],
            held.now,
        )
        .await
        .expect_err("stale fencing token must be rejected");
    assert_eq!(stale.code(), error_code::RUN_STALE_FENCING_TOKEN);

    let first = plane
        .record_usage_report(&held.runner, run_id, fence, &[line(0, held.now)], held.now)
        .await
        .expect("seq 0 recorded");
    assert_eq!(first, Some(0));

    let replay = plane
        .record_usage_report(&held.runner, run_id, fence, &[line(0, held.now)], held.now)
        .await
        .expect("replaying seq 0 is idempotent");
    assert_eq!(replay, Some(0));

    let second = plane
        .record_usage_report(
            &held.runner,
            run_id,
            fence,
            &[line(0, held.now), line(1, held.now)],
            clock::after(held.now, std::time::Duration::from_secs(2)),
        )
        .await
        .expect("seq 1 advances recorded_through");
    assert_eq!(second, Some(1));

    let (run_xmin_after, thread_xmin_after): (String, String) = sqlx::query_as(
        "SELECT l.xmin::text, s.xmin::text \
         FROM loops.runs l JOIN loops.threads s ON s.id = l.fleet_id \
         WHERE l.id = $1",
    )
    .bind(run_id)
    .fetch_one(&mut *held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("read post-usage xmins");
    assert_eq!(
        run_xmin_after, run_xmin_before,
        "mid-run usage reports must issue zero UPDATEs to loops.runs"
    );
    assert_eq!(
        thread_xmin_after, thread_xmin_before,
        "mid-run usage reports must issue zero UPDATEs to loops.threads"
    );

    sqlx::query("UPDATE loops.runs SET cancel_requested_at = clock_timestamp() WHERE id = $1")
        .bind(run_id)
        .execute(&mut *held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("mark run cancelled");
    let cancelled = plane
        .record_usage_report(&held.runner, run_id, fence, &[line(2, held.now)], held.now)
        .await
        .expect_err("cancelled run refuses continuation");
    assert_eq!(cancelled.code(), error_code::RUN_CANCELLED);

    let line_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM billing.usage_events WHERE run_id = $1 AND kind = 'model'",
    )
    .bind(run_id)
    .fetch_one(&mut *held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("count recorded model usage lines");
    assert_eq!(
        line_count, 3,
        "cancelled usage report still records known lines 0, 1, 2 idempotently"
    );

    drop(plane);
    held.fixtures.cleanup().await;
}
