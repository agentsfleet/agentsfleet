//! Short out-of-transaction DB commit helpers for `wait_recheck` transitions.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_cron::{TimerOutcome, TimerStore, TimerType};

use crate::error::{Result, query};

use super::super::{
    DurableTaskScope, DurableTasks,
    continuation::Continuation,
    github::{BoundPr, LiveHead},
    guard, head, row, sql, transaction,
};
use super::wake::HEARING;

const CONTEXT_RECHECK: &str = "recheck durable task wait";

pub(super) async fn block_waiting(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    expected_head: &str,
    reason: &'static str,
) -> Result<TimerOutcome> {
    let Some(version) = commit_block_waiting(tasks, scope, task_id, expected_head).await? else {
        return Ok(TimerOutcome::CancelledRace);
    };
    tasks.publish_changed(scope, task_id, version).await;
    let (event, durable_task_id, state) = (
        "dt_transition",
        task_id.as_str(),
        DurableTaskState::Blocked.as_str(),
    );
    tracing::info!(event, durable_task_id, state, reason);
    Ok(TimerOutcome::Fired)
}

async fn commit_block_waiting(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    expected_head: &str,
) -> Result<Option<u64>> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    guard::scope(&mut tx, scope).await?;
    let live: Option<(String, i64)> = sqlx::query_as(include_str!("sql/lock_live_wait.sql"))
        .bind(task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(expected_head)
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let Some((status, resource_version)) = live.filter(|(s, _)| HEARING.contains(&s.as_str()))
    else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    };
    let _ = status;
    sqlx::query(include_str!("../report/sql/transition.sql"))
        .bind(task_id)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(false)
        .bind([
            afd_turns::Producer::DurableTaskContinuation.as_str(),
            afd_turns::Producer::QuestionAnswer.as_str(),
        ])
        .bind(afd_turns::Producer::SubagentMessage.as_str())
        .bind(false)
        .bind(af_core::turn::status::CANCELLED)
        .execute(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    TimerStore::cancel_for_task_by_type(&mut tx, task_id, TimerType::WaitRecheck).await?;
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    let next_version = row::counter(resource_version.saturating_add(1), "resource version")?;
    Ok(Some(next_version))
}

pub(super) async fn wake_moved_head(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
) -> Result<TimerOutcome> {
    let base = Continuation::read_next(tasks, scope, task_id, CONTEXT_RECHECK).await?;
    let expected_generation = base.generation();
    let delivery = format!("head_moved:{}:{expected_generation}", moved.head);
    let continuation = base.woken_by(task_id, &delivery);
    let prepared = tasks.turns.prepare(continuation.turn()).await?;
    let Some((generation, resource_version)) = commit_moved_head(
        tasks,
        scope,
        task_id,
        target,
        moved,
        expected_generation,
        prepared,
    )
    .await?
    else {
        return Ok(TimerOutcome::CancelledRace);
    };
    let version = row::counter(resource_version, "resource version")?;
    tasks.publish_changed(scope, task_id, version).await;
    continuation.confirm(tasks).await;
    let (event, durable_task_id, state, reason) = (
        "dt_transition",
        task_id.as_str(),
        DurableTaskState::Ready.as_str(),
        "head_moved",
    );
    tracing::info!(event, durable_task_id, generation, state, reason);
    Ok(TimerOutcome::Fired)
}

async fn commit_moved_head(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    expected_generation: u64,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<Option<(i64, i64)>> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    guard::scope(&mut tx, scope).await?;
    let woken: Option<(i64, i64)> = sqlx::query_as(include_str!("sql/wake.sql"))
        .bind(task_id)
        .bind(&target.head)
        .bind(DurableTaskState::Ready.as_str())
        .bind(HEARING.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    let Some((generation, resource_version)) =
        woken.filter(|(g, _)| row::counter(*g, "generation").ok() == Some(expected_generation))
    else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    };
    let bound = stage_moved_head(&mut tx, tasks, task_id, target, moved, prepared).await?;
    if !bound {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    }
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    Ok(Some((generation, resource_version)))
}

async fn stage_moved_head(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tasks: &DurableTasks,
    task_id: &Uuid7,
    target: &BoundPr,
    moved: &LiveHead,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<bool> {
    let _ = head::advance_on(&mut *tx, task_id, &target.head, moved).await?;
    super::super::continuation::retire(&mut *tx, task_id).await?;
    TimerStore::cancel_for_task_by_type(&mut *tx, task_id, TimerType::WaitRecheck).await?;
    let admitted = tasks
        .turns
        .stage_for_lane(&mut *tx, prepared, task_id)
        .await?;
    if admitted.replayed {
        return Ok(false);
    }
    sqlx::query(sql::BIND_TURN)
        .bind(task_id)
        .bind(&admitted.stored.id)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::IDLE)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    Ok(true)
}

#[cfg(test)]
mod test_integration_races {
    #![expect(clippy::expect_used, reason = "integration test asserts race paths")]
    use super::{block_waiting, wake_moved_head};
    use crate::durable_task::{
        DurableTaskDependencies, DurableTaskScope, DurableTasks,
        github::{BoundPr, LiveHead},
    };
    use crate::run::Runs;
    use af_crypto::entropy::Entropy;
    use afd_cron::TimerOutcome;
    use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
    use afd_turns::Turns;

    fn build_tasks(db: &afd_db::Db) -> DurableTasks {
        use std::sync::Arc;
        let bus = afd_bus::test_util::unreachable();
        let runs = Runs::new(db.clone(), bus.clone(), Entropy::new());
        let turns = Turns::new(db.clone(), bus, Entropy::new());
        let deps = DurableTaskDependencies {
            admin_workspace: None,
            biller: Arc::new(afd_billing::ledger::LedgerBiller::new(db.clone())),
            providers: afd_credential::provider::Providers::new(
                db.clone(),
                Arc::new(af_crypto::secret::Kek::from_bytes([0x44; 32])),
                Entropy::new(),
            ),
            github: None,
            storage: None,
        };
        DurableTasks::new(runs, turns, deps)
    }

    const INSERT_ITEM: &str = "INSERT INTO fleet.task_items \
        (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
         durable_task_id, created_at, updated_at) \
        VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())";
    const INSERT_LANE: &str = "INSERT INTO loops.threads \
        (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
         fencing_token, run_expires_at, created_at, updated_at) \
        VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now())";
    const INSERT_TASK: &str = "INSERT INTO fleet.tasks \
        (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, objective, \
         questions, goal_hash, target, status, resource_version, generation, stop_generation, \
         input_sequence, covered_input_sequence, commit_sequence, confirmed_commit_sequence, \
         used_model_nanos, used_running_nanos, used_runs, used_commits, used_decision_calls, \
         created_at, updated_at) \
        VALUES ($1, $2, $3, $4, $5, 't', 'obj', '[]'::jsonb, repeat('b', 64), \
         '{\"kind\":\"api_only\"}'::jsonb, 'paused', 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
         now(), now())";

    async fn seed_task_rows(
        conn: &mut sqlx::PgConnection,
        tenant: &af_core::id::Uuid7,
        ws: &af_core::id::Uuid7,
        fleet: &af_core::id::Uuid7,
        task: &af_core::id::Uuid7,
    ) {
        let item = mint_id();
        let mut tx = sqlx::Acquire::begin(conn).await.expect("tx");
        sqlx::query(INSERT_ITEM)
            .bind(&item)
            .bind(fleet)
            .bind(ws)
            .bind(mint_id())
            .bind(task)
            .execute(&mut *tx)
            .await
            .expect("item");
        sqlx::query(INSERT_LANE)
            .bind(task)
            .bind(fleet)
            .bind(ws)
            .bind(tenant)
            .execute(&mut *tx)
            .await
            .expect("lane");
        sqlx::query(INSERT_TASK)
            .bind(task)
            .bind(fleet)
            .bind(ws)
            .bind(tenant)
            .bind(&item)
            .execute(&mut *tx)
            .await
            .expect("task");
        tx.commit().await.expect("commit");
    }

    async fn seed_paused_task(
        db: &afd_db::Db,
    ) -> (DurableTasks, DurableTaskScope, af_core::id::Uuid7) {
        let (tenant, ws, fleet, task) = (mint_id(), mint_id(), mint_id(), mint_id());
        let mut conn = db.acquire().await.expect("conn");
        TenantSeed::new(&tenant)
            .insert(&mut *conn)
            .await
            .expect("tenant");
        WorkspaceSeed::new(&ws, &tenant)
            .insert(&mut *conn)
            .await
            .expect("ws");
        FleetSeed::new(&fleet, &ws, &tenant, afd_state::sql::FLEET_STATUS_ACTIVE)
            .insert(&mut *conn)
            .await
            .expect("fleet");
        seed_task_rows(&mut conn, &tenant, &ws, &fleet, &task).await;
        let scope = DurableTaskScope {
            workspace_id: ws,
            fleet_id: fleet,
        };
        (build_tasks(db), scope, task)
    }

    #[tokio::test]
    async fn test_integration_recheck_commit_returns_cancelled_race_when_task_is_not_waiting() {
        let db = TestDatabase::shared().open(afd_db::DbRole::Api, &[]).await;
        let (tasks, scope, task) = seed_paused_task(&db).await;
        let head = "0".repeat(40);
        let target = BoundPr {
            installation_id: 1,
            repository_id: 1,
            repository: "o/r".into(),
            number: 1,
            branch: "fix".into(),
            base: "main".into(),
            head: head.clone(),
            tree: "1".repeat(40),
            url: "https://github.com/o/r/pull/1".into(),
        };
        let moved = LiveHead {
            head: "2".repeat(40),
            tree: "3".repeat(40),
        };
        assert_eq!(
            block_waiting(&tasks, &scope, &task, &head, "pr_closed")
                .await
                .expect("block race"),
            TimerOutcome::CancelledRace
        );
        assert_eq!(
            wake_moved_head(&tasks, &scope, &task, &target, &moved)
                .await
                .expect("wake race"),
            TimerOutcome::CancelledRace
        );
        db.close().await;
    }
}
