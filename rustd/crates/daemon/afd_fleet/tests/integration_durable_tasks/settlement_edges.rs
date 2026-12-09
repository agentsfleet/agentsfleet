//! Settlement edge tests for cumulative/run limits, waiting-question reports,
//! snapshot mismatches, and original-request exhaustion (`report/settle.rs`, `original.rs`).

use std::{borrow::Cow, sync::Arc, time::Duration};

use af_core::id::Uuid7;
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
    },
    report::Outcome,
    usage::RequestUsage,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use sqlx::Connection as _;

use super::{
    fixture::{Case, exercise},
    race_edges::wait_for_blocked_waiter,
    report_settlement::request,
};

#[tokio::test]
async fn settlement_exhaustion_question_snapshot_mismatch_and_original_request_exhaustion() {
    exercise(settle_cumulative_limit).await;
    exercise(settle_run_limit_on_unread_input).await;
    exercise(settle_blocked_waiting_question).await;
    exercise(settle_snapshot_mismatch).await;
    exercise(original_request_exhaustion_writes_stop_report).await;
}

async fn attach_task(case: &Case, tag: &str) -> Uuid7 {
    let bindings = case
        .tasks
        .bind(case.run(), &case.plan(tag, 1))
        .await
        .expect("bind");
    let task = bindings
        .items
        .first()
        .expect("item")
        .durable_task_id
        .clone()
        .expect("task id");
    case.attach(&task).await;
    task
}

fn blocked_report(task: &Uuid7) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.to_string(),
            generation: 1,
        },
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 0,
    }
}

async fn race_report_mutation(case: &Case, task: &Uuid7, sql: &'static str, at: jiff::Timestamp) {
    let mut holder = case.held.fixtures.database.acquire().await.expect("holder");
    let mut tx = holder.begin().await.expect("tx");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("pid");
    let _: Uuid7 = sqlx::query_scalar("SELECT id FROM exec.inbox WHERE id = $1 FOR UPDATE")
        .bind(&case.held.turn_id)
        .fetch_one(&mut *tx)
        .await
        .expect("lock turn");
    let req = request(case, Some(blocked_report(task)));
    let fut = commit_at(case, &req, at);
    let mutate = async {
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        sqlx::query(sql)
            .bind(task)
            .execute(&mut *tx)
            .await
            .expect("mutate");
        tx.commit().await.expect("commit");
    };
    tokio::join!(fut, mutate);
}

async fn settle_cumulative_limit(case: &Case) {
    let task = attach_task(case, "cum-limit").await;
    Box::pin(race_report_mutation(
        case,
        &task,
        "UPDATE fleet.durable_tasks SET max_running_nanos = 1, used_running_nanos = 2 WHERE id = $1",
        case.held.now,
    ))
    .await;
    assert_eq!(
        case.tasks
            .read(&case.scope, &task)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Exhausted
    );
}

async fn settle_run_limit_on_unread_input(case: &Case) {
    let task = attach_task(case, "run-limit").await;
    sqlx::query(
        "UPDATE fleet.durable_tasks SET max_runs = 1, used_runs = 1, input_sequence = 2 WHERE id = $1",
    )
    .bind(&task)
    .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("hit run limit");
    let req = request(case, Some(blocked_report(&task)));
    commit(case, &req).await;
    assert_eq!(
        case.tasks
            .read(&case.scope, &task)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Exhausted
    );
}

async fn settle_blocked_waiting_question(case: &Case) {
    let task = attach_task(case, "blocked-question").await;
    let mut req = request(case, Some(blocked_report(&task)));
    req.outcome = Outcome::Waiting;
    req.response_text = Cow::Borrowed("Need confirmation?");
    commit(case, &req).await;
    assert_eq!(
        case.tasks
            .read(&case.scope, &task)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Blocked
    );
}

async fn settle_snapshot_mismatch(case: &Case) {
    let task = attach_task(case, "snap-mismatch").await;
    let at = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    Box::pin(race_report_mutation(
        case,
        &task,
        "UPDATE fleet.durable_tasks SET goal_digest = repeat('f', 64) WHERE id = $1",
        at,
    ))
    .await;
    assert_eq!(
        case.tasks
            .read(&case.scope, &task)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Blocked
    );
}

async fn original_request_exhaustion_writes_stop_report(case: &Case) {
    let task = attach_task(case, "orig-exhaust").await;
    case.held
        .fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    let mut conn = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("UPDATE fleet.durable_tasks SET max_running_nanos = 1, used_running_nanos = 1 WHERE id = $1")
        .bind(&task)
        .execute(&mut *conn)
        .await
        .expect("spend the running time");
    sqlx::query(
        "UPDATE exec.attempts SET run_expires_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(&case.held.run_key)
    .execute(&mut *conn)
    .await
    .expect("expire run");
    sqlx::query("UPDATE exec.lanes SET run_expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(&task)
        .execute(&mut *conn)
        .await
        .expect("expire task thread");
    drop(conn);
    let at = af_core::clock::after(case.held.now, Duration::from_secs(5));
    let lines = [RequestUsage {
        seq: 1,
        at,
        input_tokens: 1_000,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 500,
    }];
    case.held
        .fixtures
        .plane()
        .record_usage_report(
            &case.held.runner,
            &case.held.run_key,
            case.held.fence.as_u64(),
            &lines,
            at,
        )
        .await
        .expect_err("expired task run refuses continuation");
    assert_eq!(
        case.tasks
            .read(&case.scope, &task)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Exhausted
    );
}

async fn commit(case: &Case, req: &af_wire::report::ReportRequest<'_>) {
    let at = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    commit_at(case, req, at).await;
}

async fn commit_at(case: &Case, req: &af_wire::report::ReportRequest<'_>, at: jiff::Timestamp) {
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
    plane
        .report_with(
            &case.held.runner,
            req,
            at,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("report commits");
}
