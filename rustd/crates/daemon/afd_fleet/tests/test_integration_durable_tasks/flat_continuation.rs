//! Flat durable-task continuation settlement commits without `SAVEPOINT`
//! subtransactions and without acquiring conflicting `fleet.fleets` locks.

use std::{sync::Arc, time::Duration};

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use sqlx::Connection as _;

use super::{
    fixture::{Case, exercise},
    report_settlement::request,
};

const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) async fn seed_ready_task_checkpoint(
    case: &Case,
    task_id: &Uuid7,
    run_id: &Uuid7,
    fence: u64,
) -> Uuid7 {
    let cp = afd_db::test_util::mint_id();
    let page = afd_db::test_util::mint_id();
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query(
        "INSERT INTO runner.checkpoints \
            (id, thread_id, durable_task_id, fleet_id, workspace_id, generation, owner_run_id, \
             owner_fence, page_ids, upload_budget_bytes, uploaded_bytes, repository, \
             manifest, runtime_env, task_state, expires_at, ready_at, created_at, updated_at) \
         VALUES ($1, $4, $4, $3, $2, 1, $5, $6, ARRAY[$7::uuid], 1024, 0, '', \
             jsonb_build_object('format_version', 1, 'cipher', 'aes-256-gcm', 'logical_bytes', 0, 'entry_count', 0, 'manifest_root', 'root'), \
             jsonb_build_object('toolbox_digest', 'tb'), \
             jsonb_build_object('durable_task_generation', 1, 'stop_generation', 0, 'mode', 'overlay', 'covered_input_sequence', 0, 'effect_watermark', 0), \
             clock_timestamp() + interval '1 hour', \
             clock_timestamp(), now(), now())",
    )
    .bind(&cp)
    .bind(&case.scope.workspace_id)
    .bind(&case.scope.fleet_id)
    .bind(task_id)
    .bind(run_id)
    .bind(fence.cast_signed())
    .bind(&page)
    .execute(&mut *db)
    .await
    .expect("seed ready checkpoint");
    sqlx::query("UPDATE fleet.tasks SET checkpoint_id = $2, checkpoint_sequence = 1 WHERE id = $1")
        .bind(task_id)
        .bind(&cp)
        .execute(&mut *db)
        .await
        .expect("attach checkpoint");
    cp
}

async fn assert_flat_tx_and_ready_lane(case: &Case, task_id: &Uuid7) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let (attempt_xmin, task_xmin, inbox_xmin, ready_set): (String, String, String, bool) =
        sqlx::query_as(
            "SELECT a.xmin::text, t.xmin::text, i.xmin::text, l.ready_at IS NOT NULL \
             FROM loops.runs a \
             JOIN fleet.tasks t ON t.id = $2 \
             JOIN loops.threads l ON l.id = $2 \
             JOIN loops.active_turns i ON i.thread_id = $2 \
               AND i.durable_task_id = $2 \
               AND i.durable_task_generation = 2 \
             WHERE a.id = $1",
        )
        .bind(&case.held.run_key)
        .bind(task_id)
        .fetch_one(&mut *db)
        .await
        .expect("read settled xmins and task lane readiness");
    assert!(
        ready_set,
        "durable task lane must stamp ready_at after flat continuation settlement"
    );
    assert_eq!(
        attempt_xmin, task_xmin,
        "attempt settlement and task transition must share one top-level xid"
    );
    assert_eq!(
        attempt_xmin, inbox_xmin,
        "continuation insert must share the top-level xid (zero SAVEPOINT subtransactions)"
    );
    let (has_lane_fk, has_xor_check, lane_not_null): (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'fk_tasks_thread'), \
                EXISTS (SELECT 1 FROM pg_constraint \
                         WHERE conrelid = 'runner.checkpoints'::regclass \
                           AND contype = 'c' \
                           AND pg_get_constraintdef(oid) LIKE '%turn_id%' \
                           AND pg_get_constraintdef(oid) LIKE '%durable_task_id%'), \
                (SELECT attnotnull FROM pg_attribute \
                  WHERE attrelid = 'runner.checkpoints'::regclass AND attname = 'thread_id')",
    )
    .fetch_one(&mut *db)
    .await
    .expect("inspect schema constraints");
    assert!(
        has_lane_fk,
        "fleet.tasks must bind 1:1 FK onto loops.threads"
    );
    assert!(
        !has_xor_check,
        "legacy checkpoint XOR constraint must be deleted"
    );
    assert!(lane_not_null, "runner.checkpoints.lane_id must be NOT NULL");
}

async fn settle_under_fleet_share(case: &Case, req: &af_wire::report::ReportRequest<'_>) {
    let mut locker = case.held.fixtures.database.acquire().await.expect("locker");
    let mut fleet_share = locker.begin().await.expect("begin fleet share");
    let held_fleet_id: Uuid7 =
        sqlx::query_scalar("SELECT id FROM fleet.fleets WHERE id = $1 FOR SHARE")
            .bind(&case.scope.fleet_id)
            .fetch_one(&mut *fleet_share)
            .await
            .expect("hold FOR SHARE on fleet.fleets");
    assert_eq!(held_fleet_id, case.scope.fleet_id);

    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
    let at = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    tokio::time::timeout(
        SETTLE_TIMEOUT,
        plane.report_with(
            &case.held.runner,
            req,
            at,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        ),
    )
    .await
    .expect("continuation settlement must not block behind fleet FOR SHARE lock")
    .expect("continuation settlement commits cleanly");

    fleet_share
        .rollback()
        .await
        .expect("release fleet FOR SHARE lock");
}

#[tokio::test]
async fn test_integration_durable_task_continuation_flat_tx_no_fleet_lock() {
    exercise(async |case: &Case| {
        let task_id = case
            .tasks
            .bind(case.run(), &case.plan("flat-cont", 1))
            .await
            .expect("bind task")
            .items
            .first()
            .and_then(|item| item.durable_task_id.clone())
            .expect("bound task id");
        case.attach(&task_id).await;
        let cp = seed_ready_task_checkpoint(
            case,
            &task_id,
            &case.held.run_key,
            case.run().fencing_token,
        )
        .await;
        let req = request(
            case,
            Some(DurableTaskReport {
                durable_task: DecisionDurableTaskVersion {
                    durable_task_id: task_id.to_string(),
                    generation: 1,
                },
                disposition: DurableTaskDisposition::Continue,
                decision_call_id: None,
                checkpoint_id: Some(cp.to_string()),
                covered_input_sequence: 0,
                effect_watermark: 0,
            }),
        );
        settle_under_fleet_share(case, &req).await;
        let snapshot = case
            .tasks
            .read(&case.scope, &task_id)
            .await
            .expect("read settled task");
        assert_eq!(snapshot.context.state, DurableTaskState::Ready);
        assert_eq!(snapshot.context.generation, 2);
        assert_flat_tx_and_ready_lane(case, &task_id).await;
    })
    .await;
}
