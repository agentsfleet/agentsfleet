//! Every lane mutation (report, usage report, inbox fold, and checkpoint commit)
//! refuses a stale `fencing_token` or mismatched `active_run_id` with HTTP
//! 409 (`RUN_STALE_FENCING_TOKEN`) and leaves database state completely intact.

use std::borrow::Cow;

use af_core::{clock, error_code, id::Uuid7};
use af_wire::{
    fold::FoldRequest,
    report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
    run::TurnWorkspace,
    usage::RequestUsage,
};
use afd_fleet::run::Billed;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use super::{Case, Checked, manifest::Pending, storage::Files};
use crate::{seed, support::Fixtures};

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct LaneSnapshot {
    lane_fence: i64,
    active_run_id: Option<Uuid7>,
    attempt1_status: String,
    inbox_assigned: i64,
    message_count: i64,
    usage_count: i64,
    ready_checkpoints: i64,
    head_checkpoint_id: Option<Uuid7>,
}

async fn snapshot(case: &Case) -> Checked<LaneSnapshot> {
    let mut db = case.fixtures.database.acquire().await?;
    Ok(sqlx::query_as(
        "SELECT l.fencing_token AS lane_fence, \
                l.active_run_id, \
                a1.status AS attempt1_status, \
                (SELECT count(*) FROM loops.active_turns i \
                  WHERE i.thread_id = $1 AND i.input_run_id = $2) AS inbox_assigned, \
                (SELECT count(*) FROM loops.done_turns m WHERE m.thread_id = $1) AS message_count, \
                (SELECT count(*) FROM billing.usage_events u WHERE u.run_id = $2) AS usage_count, \
                (SELECT count(*) FROM runner.checkpoints c \
                  WHERE c.thread_id = $1 AND c.ready_at IS NOT NULL) AS ready_checkpoints, \
                (SELECT h.head_checkpoint_id FROM runner.checkpoint_heads h \
                  WHERE h.turn_id = $3) AS head_checkpoint_id \
         FROM loops.threads l \
         JOIN loops.runs a1 ON a1.id = $2 \
         WHERE l.id = $1",
    )
    .bind(&case.acquired.fleet_id)
    .bind(&case.issued.run_id)
    .bind(&case.acquired.turn_id)
    .fetch_one(&mut *db)
    .await?)
}

fn report_for(case: &Case) -> ReportRequest<'_> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        run_id: Cow::Borrowed(case.issued.run_id.as_str()),
        turn_id: Cow::Borrowed(case.acquired.turn_id.as_str()),
        fencing_token: case.acquired.fence.as_u64(),
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("late stale attempt answer"),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 100,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(case.acquired.turn_id.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        durable_task: None,
        folded_through_sequence: None,
        share_overlay: None,
    }
}

const fn sample_usage(at: jiff::Timestamp) -> RequestUsage {
    RequestUsage {
        seq: 0,
        at,
        input_tokens: 250,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 50,
    }
}

fn expect_stale<T>(result: afd_fleet::Result<T>, label: &str) -> Checked {
    let Err(err) = result else {
        return Err(format!("{label} must be rejected 409").into());
    };
    assert_eq!(err.code(), error_code::RUN_STALE_FENCING_TOKEN, "{label}");
    Ok(())
}

async fn assert_all_four_mutations_rejected_409(files: &Files, pending: &Pending) -> Checked {
    let before = snapshot(&files.case).await?;
    let plane = files.case.fixtures.plane();
    let now = clock::now();
    let attempt1 = &files.case.issued.run_id;
    let fence1 = files.case.acquired.fence.as_u64();
    expect_stale(
        plane
            .report_with(
                &files.case.runner,
                &report_for(&files.case),
                now,
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await,
        "stale report",
    )?;
    expect_stale(
        plane
            .record_usage_report(
                &files.case.runner,
                attempt1,
                fence1,
                &[sample_usage(now)],
                now,
            )
            .await,
        "stale usage report",
    )?;
    expect_stale(
        plane
            .folds(
                &files.case.runner,
                attempt1,
                &FoldRequest {
                    fencing_token: fence1,
                    after_sequence: 0,
                },
            )
            .await,
        "stale inbox fold",
    )?;
    let Err(cp_err) = pending.commit(files, &[]).await else {
        return Err("stale checkpoint commit must be rejected 409".into());
    };
    assert!(
        cp_err
            .downcast_ref::<afd_fleet::Error>()
            .is_some_and(|err| err.code() == error_code::RUN_STALE_FENCING_TOKEN),
        "checkpoint commit must refuse with RUN_STALE_FENCING_TOKEN: {cp_err}"
    );
    assert_eq!(snapshot(&files.case).await?, before);
    Ok(())
}

async fn issue_attempt_two(files: &Files) -> Checked<Uuid7> {
    let mut db = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "UPDATE loops.threads \
         SET run_expires_at = clock_timestamp() - interval '1 second', \
             active_run_id = NULL, active_connection_id = NULL, \
             ready_at = clock_timestamp() \
         WHERE id = $1",
    )
    .bind(&files.case.acquired.fleet_id)
    .execute(&mut *db)
    .await?;
    drop(db);

    let acquired2 = seed::select_fleet(
        &files.case.runs,
        &files.case.foreign,
        &files.case.acquired.fleet_id,
    )
    .await
    .ok_or("attempt 2 must acquire the lapsed lane")?;
    assert!(acquired2.fence.as_u64() > files.case.acquired.fence.as_u64());
    let issued2 = files
        .case
        .runs
        .issue(
            &files.case.foreign,
            &acquired2,
            Billed {
                tenant_id: &acquired2.opened.tenant_id,
                posture: seed::POSTURE,
                provider: seed::PROVIDER,
                model: seed::MODEL,
            },
            clock::now(),
        )
        .await?
        .ok()
        .ok_or("attempt 2 must issue cleanly")?;
    Ok(issued2.run_id)
}

async fn set_matching_fence_mismatched_attempt(files: &Files, attempt2_id: &Uuid7) -> Checked {
    let mut db = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "UPDATE loops.threads \
         SET fencing_token = $2, last_runner_id = $3, \
             run_expires_at = clock_timestamp() + interval '1 minute', \
             active_run_id = $4 \
         WHERE id = $1",
    )
    .bind(&files.case.acquired.fleet_id)
    .bind(files.case.acquired.fence.as_i64())
    .bind(&files.case.runner)
    .bind(attempt2_id)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE loops.runs \
         SET status = 'active', run_expires_at = clock_timestamp() + interval '1 minute' \
         WHERE id = $1",
    )
    .bind(&files.case.issued.run_id)
    .execute(&mut *db)
    .await?;
    Ok(())
}

#[tokio::test]
async fn test_integration_lane_mutations_reject_stale_fence_or_attempt() -> Checked {
    let files =
        Files::for_case(Case::with_fixtures(Fixtures::create_isolated().await).await?).await?;
    let pending = Pending::allocate(&files, &[], TurnWorkspace::ApiOnly, None).await?;
    Turns::for_tests(
        files.case.fixtures.database.clone(),
        afd_bus::test_util::unreachable(),
    )
    .admit(IncomingTurn {
        producer: Producer::Steer,
        key: Key::Unrepeatable,
        fleet: &files.case.acquired.fleet_id,
        workspace: &files.case.acquired.workspace_id,
        actor: &afd_turns::view::steer_actor("fence-tester"),
        event_type: af_wire::turn::TurnKind::Chat,
        request_json: r#"{"message":"follow-up while attempt 1 runs"}"#,
        reply: Reply::None,
        sender_id: None,
    })
    .await?;
    let attempt2_id = issue_attempt_two(&files).await?;
    assert_ne!(attempt2_id, files.case.issued.run_id);
    assert_all_four_mutations_rejected_409(&files, &pending).await?;
    set_matching_fence_mismatched_attempt(&files, &attempt2_id).await?;
    assert_all_four_mutations_rejected_409(&files, &pending).await?;
    files.finish().await;
    Ok(())
}
