//! Idempotent replay lookup for immutable checkpoint capture plans.

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointPlan, CheckpointPlanInput};

use super::row::{Pin, Plan};
use crate::{
    Result,
    durable_task::{DurableTaskRefusal, guard as durable_task_guard},
    error::query,
};

#[derive(sqlx::FromRow)]
struct Receipt {
    checkpoint_id: Uuid7,
    request_digest: String,
}

pub(super) async fn replay_existing(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &str,
    task: &Uuid7,
    digest: &str,
    input: &CheckpointPlanInput,
) -> Result<Option<CheckpointPlan>> {
    let existing: Option<Receipt> = sqlx::query_as(include_str!("sql/plan_replay.sql"))
        .bind(scope)
        .bind(durable_task_guard::wire(&input.operation_id)?)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query("read immutable checkpoint plan replay"))?;
    let Some(receipt) = existing else {
        return Ok(None);
    };
    if receipt.request_digest != digest {
        return Err(DurableTaskRefusal::ReplayConflict.into());
    }
    let id = receipt.checkpoint_id;
    let plan = Plan::load(tx, &id, task).await?;
    let pin: Pin = sqlx::query_as(include_str!("sql/plan_pin.sql"))
        .bind(&id)
        .bind("writer")
        .fetch_one(&mut **tx)
        .await
        .map_err(query("read original checkpoint writer pin"))?;
    Ok(Some(plan.wire(&pin, true)?))
}
