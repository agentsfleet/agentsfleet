//! Ownership, the per-call binding and its immutable receipt share one transaction.

use super::super::{
    DurableTaskBinding, DurableTaskBindings, DurableTaskRun, DurableTaskScope, DurableTasks,
    PreparedPlan, guard, transaction,
};
use super::{
    CONTEXT,
    prepare::Wake,
    replay, source,
    write::{Writer, Written},
};
use crate::{Result, error::query};
use af_core::id::Uuid7;
use afd_turns::PreparedTurn;

pub(super) struct Committed {
    pub bindings: DurableTaskBindings,
    pub queued: Vec<usize>,
    pub announced: Vec<(Uuid7, u64)>,
}

pub(super) async fn commit(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    plan: &PreparedPlan,
    scope: &DurableTaskScope,
    mut identities: Vec<DurableTaskBinding>,
    continuations: &[Option<Wake>],
    prepared: Vec<Option<PreparedTurn<'_>>>,
) -> Result<Committed> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::run(&mut tx, run).await?;
    let source = source::lock(&mut tx, run, &current, plan).await?;
    if let Some(bindings) = replay::read(&mut tx, &current, plan).await? {
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);
        return Ok(Committed {
            bindings,
            queued: Vec::new(),
            announced: Vec::new(),
        });
    }
    prepare_write(&mut tx, &current, &source, plan, &identities).await?;
    let Written {
        bound,
        queued,
        announced,
    } = Writer {
        tasks,
        current: &current,
        source: &source,
        plan,
    }
    .apply(&mut tx, &mut identities, continuations, prepared)
    .await?;
    let bindings = finalize_bindings(
        &mut tx,
        scope,
        current.execution_deadline(),
        bound,
        identities,
    )
    .await?;
    tx.commit().await.map_err(query(CONTEXT))?;
    transaction::recycle(connection);
    Ok(Committed {
        bindings,
        queued,
        announced,
    })
}

async fn prepare_write(
    connection: &mut sqlx::PgConnection,
    current: &guard::RunRow,
    source: &source::Source,
    plan: &PreparedPlan,
    identities: &[DurableTaskBinding],
) -> Result<()> {
    source::check(
        source,
        plan.items.iter().map(super::super::PreparedItem::action),
    )?;
    if !source.interpreted {
        sqlx::query(include_str!("sql/mark_interpreted.sql"))
            .bind(&plan.source_turn_id)
            .bind(&current.fleet_id)
            .bind(&current.workspace_id)
            .execute(&mut *connection)
            .await
            .map_err(query("mark source turn interpreted"))?;
    }
    lock_steered_task_lanes(
        connection,
        &current.fleet_id,
        &current.workspace_id,
        plan,
        identities,
    )
    .await
}

async fn finalize_bindings(
    connection: &mut sqlx::PgConnection,
    scope: &DurableTaskScope,
    execution_deadline: Option<jiff::Timestamp>,
    bound: Option<Uuid7>,
    items: Vec<DurableTaskBinding>,
) -> Result<DurableTaskBindings> {
    let current_durable_task = match bound {
        Some(id) => Some(
            super::super::read::on(connection, scope, &id)
                .await?
                .context,
        ),
        None => None,
    };
    Ok(DurableTaskBindings {
        items,
        current_durable_task,
        execution_deadline,
        replayed: false,
    })
}

/// Locks every steered task's `loops.threads` row in ascending id order before
/// `input::accept` locks `fleet.tasks`, preserving the daemon's global
/// `loops.threads -> fleet.tasks -> seed-3` lock order.
async fn lock_steered_task_lanes(
    connection: &mut sqlx::PgConnection,
    fleet_id: &Uuid7,
    workspace_id: &Uuid7,
    plan: &PreparedPlan,
    identities: &[DurableTaskBinding],
) -> Result<()> {
    let mut task_ids: Vec<Uuid7> = plan
        .items
        .iter()
        .zip(identities.iter())
        .filter_map(|(item, binding)| match item {
            super::super::PreparedItem::Steer { .. } => binding.durable_task_id.clone(),
            super::super::PreparedItem::New { .. } => None,
        })
        .collect();
    task_ids.sort();
    task_ids.dedup();
    if task_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(include_str!("sql/lock_task_lanes.sql"))
        .bind(&task_ids)
        .bind(fleet_id)
        .bind(workspace_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(query("lock steered task lanes"))?;
    Ok(())
}
