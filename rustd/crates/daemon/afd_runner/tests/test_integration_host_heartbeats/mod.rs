//! host-connection heartbeat renewals, transient reconnect reuse, and bulk reaping proofs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod contention;
mod fixture;
mod parked;
mod reap;
mod renew;
mod renew_refusals;

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_wire::{
    protocol::{Answer, Down, Up, UsageAckResponse},
    usage::{RequestLines, RequestUsage},
};
use afd_runner::{NO_REPORT, capacity::authority::Decision};

use self::fixture::HeartbeatFixture;

// Coverage runs these tests in one process. An expiry sweep claims every due host.
static EXPIRY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn test_integration_host_connection_heartbeat_renews_in_one_update_and_streams_usage() {
    let fixture = HeartbeatFixture::create(16).await;
    let confirmed = open_connection(&fixture, None).await;
    let attempts = fixture
        .seed_attempts(confirmed.authority.connection(), 16, 1)
        .await;
    let attempt_ids: Vec<Uuid7> = attempts.iter().map(|(_, run)| run.clone()).collect();
    let before_attempts = snapshot_attempts(&fixture, &attempt_ids).await;
    assert_eq!(before_attempts.len(), 16);

    verify_three_heartbeats(&fixture, &confirmed, &attempt_ids).await;

    // Zero mid-run updates on any of the 16 active attempts (ctid + updated_at unchanged).
    let after_attempts = snapshot_attempts(&fixture, &attempt_ids).await;
    assert_eq!(
        before_attempts, after_attempts,
        "host heartbeats must issue zero updates on active attempt rows"
    );

    let (fleet_0, run_0) = attempts.first().expect("16 attempts").clone();
    verify_idempotent_usage_stream(&fixture, &fleet_0, &run_0).await;
    fixture.cleanup().await;
}

async fn open_connection(
    fixture: &HeartbeatFixture,
    previous: Option<&Uuid7>,
) -> afd_runner::capacity::authority::Confirmed {
    let Decision::Allowed(prepared) = fixture
        .runners
        .prepare_connection(
            &fixture.runner_id,
            fixture.digest.clone(),
            previous,
            None,
            clock::now(),
        )
        .await
        .expect("prepare connection")
    else {
        panic!("expected prepared connection");
    };
    assert!(format!("{prepared:?}").contains("Prepared"));
    let Decision::Allowed(confirmed) = fixture
        .runners
        .confirm_heartbeat(prepared)
        .await
        .expect("confirm connection")
    else {
        panic!("expected confirmed connection");
    };
    confirmed
}

async fn snapshot_attempts(
    fixture: &HeartbeatFixture,
    attempt_ids: &[Uuid7],
) -> Vec<(Uuid7, String, jiff_sqlx::Timestamp)> {
    sqlx::query_as(
        "SELECT id, ctid::text, updated_at FROM loops.runs WHERE id = ANY($1) ORDER BY id",
    )
    .bind(attempt_ids)
    .fetch_all(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("read attempts snapshot")
}

async fn verify_three_heartbeats(
    fixture: &HeartbeatFixture,
    confirmed: &afd_runner::capacity::authority::Confirmed,
    attempt_ids: &[Uuid7],
) {
    let mut prev_expiry = confirmed.heartbeat_expires_at;
    for beat_idx in 0..3 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let Decision::Allowed(beat) = fixture
            .runners
            .renew_connection(
                &confirmed.authority,
                &NO_REPORT,
                None,
                attempt_ids,
                clock::now(),
            )
            .await
            .expect("renew host heartbeat")
        else {
            panic!("heartbeat {beat_idx} must succeed");
        };
        let next_expiry = beat
            .heartbeat_expires_at
            .expect("heartbeat_expires_at returned");
        assert!(
            next_expiry > prev_expiry,
            "beat {beat_idx} must advance runner.connections.heartbeat_expires_at"
        );
        assert!(
            beat.cancel_attempts.is_empty(),
            "all 16 attempts remain live"
        );
        prev_expiry = next_expiry;
    }
}

async fn verify_idempotent_usage_stream(
    fixture: &HeartbeatFixture,
    fleet_0: &Uuid7,
    run_0: &Uuid7,
) {
    for (req_id, seq, input_tokens) in [(10u64, 0u32, 120u32), (11, 1, 240), (12, 1, 240)] {
        let up = Up::UsageReport {
            request_id: std::num::NonZeroU64::new(req_id).expect("nonzero"),
            attempt_id: run_0.as_str().into(),
            fencing_token: 1,
            seq,
            lines: RequestLines(vec![RequestUsage {
                seq,
                at: clock::now(),
                input_tokens,
                cached_input_tokens: 0,
                cache_write_tokens: 0,
                cache_write_5m_tokens: 0,
                cache_write_1h_tokens: 0,
                output_tokens: 40,
            }]),
        };
        let encoded = serde_json::to_string(&up).expect("encode usage report");
        let Up::UsageReport {
            request_id,
            attempt_id,
            lines,
            ..
        } = serde_json::from_str::<Up<'_>>(&encoded).expect("decode usage report")
        else {
            panic!("expected UsageReport");
        };
        let mut recorded_through = None;
        for line in &lines.0 {
            insert_usage_event(fixture, fleet_0, run_0, line).await;
            recorded_through =
                Some(recorded_through.map_or(line.seq, |cur: u32| cur.max(line.seq)));
        }
        let ack = Down::UsageAck {
            request_id,
            attempt_id,
            answer: Answer::Ok {
                response: UsageAckResponse { recorded_through },
            },
        };
        let Down::UsageAck {
            answer: Answer::Ok { response },
            ..
        } = serde_json::from_str::<Down<'_>>(&serde_json::to_string(&ack).expect("encode ack"))
            .expect("decode ack")
        else {
            panic!("expected UsageAck");
        };
        assert_eq!(response.recorded_through, Some(seq));
    }

    let line_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing.usage_events WHERE run_id = $1")
            .bind(run_0)
            .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
            .await
            .expect("count usage lines");
    assert_eq!(line_count, 2, "duplicate seq 1 replay must stay idempotent");
}

async fn insert_usage_event(
    fixture: &HeartbeatFixture,
    fleet_0: &Uuid7,
    run_0: &Uuid7,
    line: &RequestUsage,
) {
    sqlx::query(
        "INSERT INTO billing.usage_events \
         (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, \
          provider, model, posture, requested_at, input_token_count, \
          cached_input_token_count, cache_write_token_count, cache_write_5m_token_count, \
          cache_write_1h_token_count, output_token_count, runtime_ms, \
          platform_model_price_id, unpriced_token_count, charged_nanos, created_at) \
         VALUES (uuidv7(), $1, 'model', $2, $3, $4, $5, 'heartbeat-fleet-0', NULL, \
                 'openai', 'gpt-4o-mini', 'platform', now(), $6, 0, 0, 0, 0, $7, 0, \
                 NULL, 0, 1000, now()) \
         ON CONFLICT (run_id, kind, seq) DO NOTHING",
    )
    .bind(run_0)
    .bind(i64::from(line.seq))
    .bind(&fixture.tenant)
    .bind(&fixture.workspace)
    .bind(fleet_0)
    .bind(i64::from(line.input_tokens))
    .bind(i64::from(line.output_tokens))
    .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("upsert usage line");
}
