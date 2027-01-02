//! Short out-of-transaction DB commit helpers for `wait_recheck` transitions.

use af_wire::durable_task::{DurableTaskCheck, DurableTaskState};
use afd_cron::{ClaimedTimer, TimerOutcome, TimerStore, TimerType};

use crate::error::{Result, query};

use super::super::{
    DurableTasks, continuation::Continuation, github::LiveHead, head, row, sql, transaction,
};
use super::{recheck::ActiveWait, wake::HEARING};

const CONTEXT_RECHECK: &str = "recheck durable task wait";

pub(super) async fn block_waiting(
    tasks: &DurableTasks,
    wait: &ActiveWait,
    reason: &'static str,
) -> Result<TimerOutcome> {
    let Some(version) = commit_block_waiting(tasks, wait).await? else {
        return Ok(TimerOutcome::CancelledRace);
    };
    tasks
        .publish_changed(&wait.scope, &wait.task_id, version)
        .await;
    let (event, durable_task_id, state) = (
        "dt_transition",
        wait.task_id.as_str(),
        DurableTaskState::Blocked.as_str(),
    );
    tracing::info!(event, durable_task_id, state, reason);
    Ok(TimerOutcome::Fired)
}

async fn commit_block_waiting(tasks: &DurableTasks, wait: &ActiveWait) -> Result<Option<u64>> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    let Some(current) = wait.lock_on(&mut tx).await? else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(None);
    };
    let task_id = &wait.task_id;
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
    let next_version = row::counter(
        current.resource_version.saturating_add(1),
        "resource version",
    )?;
    Ok(Some(next_version))
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Wake<'a> {
    Moved(&'a LiveHead),
    Settled(&'a [DurableTaskCheck]),
}

enum Commit {
    Cancelled,
    Retry,
    Woke(i64, i64),
}

pub(super) async fn wake_rechecked(
    tasks: &DurableTasks,
    wait: &ActiveWait,
    wake: Wake<'_>,
    timer: Option<&ClaimedTimer>,
) -> Result<TimerOutcome> {
    let (scope, task_id) = (&wait.scope, &wait.task_id);
    let base = Continuation::read_next(tasks, scope, task_id, CONTEXT_RECHECK).await?;
    let expected_generation = base.generation();
    if row::counter(wait.generation, "generation")?.checked_add(1) != Some(expected_generation) {
        return Ok(TimerOutcome::CancelledRace);
    }
    let (reason, delivery) = match wake {
        Wake::Moved(moved) => (
            "head_moved",
            format!(
                "head_moved:{}:{expected_generation}:{}",
                moved.head, wait.sequence
            ),
        ),
        Wake::Settled(_) => (
            "check_result",
            format!("recheck:{}:{}", wait.generation, wait.sequence),
        ),
    };
    let continuation = base.woken_by(task_id, &delivery);
    let prepared = tasks.turns.prepare(continuation.turn()).await?;
    let (generation, resource_version) = match commit_wake(tasks, wait, wake, prepared).await? {
        Commit::Cancelled => return Ok(TimerOutcome::CancelledRace),
        Commit::Retry => return Ok(super::recheck::reschedule(timer)),
        Commit::Woke(generation, version) => (generation, version),
    };
    let version = row::counter(resource_version, "resource version")?;
    tasks.publish_changed(scope, task_id, version).await;
    continuation.confirm(tasks).await;
    let (event, durable_task_id, state) = (
        "dt_transition",
        task_id.as_str(),
        DurableTaskState::Ready.as_str(),
    );
    tracing::info!(event, durable_task_id, generation, state, reason);
    Ok(TimerOutcome::Fired)
}

async fn commit_wake(
    tasks: &DurableTasks,
    wait: &ActiveWait,
    wake: Wake<'_>,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<Commit> {
    let mut conn = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut conn).await?;
    let Some(current) = wait.lock_on(&mut tx).await? else {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(Commit::Cancelled);
    };
    // The observed checks and their continuation must commit together.
    if let Wake::Settled(checks) = wake {
        if !current.checks_current {
            tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
            transaction::recycle(conn);
            return Ok(Commit::Retry);
        }
        wait.update_checks_on(&mut tx, checks).await?;
    }
    let woken: (i64, i64) = sqlx::query_as(include_str!("sql/wake.sql"))
        .bind(&wait.task_id)
        .bind(&wait.target.head)
        .bind(DurableTaskState::Ready.as_str())
        .bind(HEARING.as_slice())
        .fetch_one(&mut *tx)
        .await
        .map_err(query(CONTEXT_RECHECK))?;
    if !stage_wake(&mut tx, tasks, wait, wake, prepared).await? {
        tx.rollback().await.map_err(query(CONTEXT_RECHECK))?;
        transaction::recycle(conn);
        return Ok(Commit::Cancelled);
    }
    tx.commit().await.map_err(query(CONTEXT_RECHECK))?;
    transaction::recycle(conn);
    Ok(Commit::Woke(woken.0, woken.1))
}

async fn stage_wake(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tasks: &DurableTasks,
    wait: &ActiveWait,
    wake: Wake<'_>,
    prepared: afd_turns::PreparedTurn<'_>,
) -> Result<bool> {
    let task_id = &wait.task_id;
    if let Wake::Moved(moved) = wake {
        let _ = head::advance_on(&mut *tx, task_id, &wait.target.head, moved).await?;
    }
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
    use super::{ActiveWait, Wake, block_waiting, wake_rechecked};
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
        let target = BoundPr {
            installation_id: 1,
            repository_id: 1,
            repository: "o/r".into(),
            number: 1,
            branch: "fix".into(),
            base: "main".into(),
            head: "0".repeat(40),
            tree: "1".repeat(40),
            url: "https://github.com/o/r/pull/1".into(),
        };
        let moved = LiveHead {
            head: "2".repeat(40),
            tree: "3".repeat(40),
        };
        let wait = ActiveWait {
            scope,
            task_id: task,
            target,
            generation: 2,
            sequence: 1,
            observed_checks: None,
        };
        assert_eq!(
            block_waiting(&tasks, &wait, "pr_closed")
                .await
                .expect("block race"),
            TimerOutcome::CancelledRace
        );
        assert_eq!(
            wake_rechecked(&tasks, &wait, Wake::Moved(&moved), None)
                .await
                .expect("wake race"),
            TimerOutcome::CancelledRace
        );
        db.close().await;
    }
}
