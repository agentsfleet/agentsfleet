//! Evidence and checkpoint verification for task report settlement.

use super::{DurableTaskSettlement, PreparedReport, settle::Current};
use crate::{Result, durable_task::Github, error::query};
use af_core::id::Uuid7;
use af_wire::{
    decision::GoalStop,
    durable_task::{DurableTaskDisposition, DurableTaskState},
};
use sqlx::PgConnection;

pub(super) async fn decide(
    connection: &mut PgConnection,
    current: &Current,
    settlement: &DurableTaskSettlement<'_>,
) -> Result<Option<(DurableTaskState, Option<&'static str>)>> {
    let plan = settlement.plan;
    let Some(input) = plan.input.as_ref() else {
        return Ok(None);
    };
    if let Some(call) = &input.decision_call_id {
        let active: Option<Uuid7> = sqlx::query_scalar(include_str!("profile.sql"))
            .bind(crate::durable_task::guard::wire(call)?)
            .bind(&plan.run_id)
            .bind(&plan.runner_id)
            .bind(crate::run::sql::RUNNER_STATUS_ACTIVE)
            .bind(crate::run::sql::FLEET_STATUS_ACTIVE)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("recheck native goal profile at final report commit"))?;
        if active.is_none() {
            return Ok(None);
        }
    }
    if let Some(target) = &plan.target
        && let Err(fault) =
            Github::hold_authority(connection, &plan.scope, target.installation_id).await
    {
        if fault.is_datastore_unavailable() {
            return Err(fault);
        }
        return Ok(None);
    }
    if !current.effects_resolved {
        return Ok(None);
    }
    if input.covered_input_sequence != current.covered_input_sequence.unsigned_abs()
        || input.effect_watermark != current.confirmed_effect_watermark.unsigned_abs()
    {
        return Ok(None);
    }
    next(connection, current, plan, input).await
}

async fn next(
    connection: &mut PgConnection,
    current: &Current,
    plan: &PreparedReport,
    input: &af_wire::durable_task::DurableTaskReport,
) -> Result<Option<(DurableTaskState, Option<&'static str>)>> {
    match input.disposition {
        DurableTaskDisposition::Blocked => Ok(Some((
            DurableTaskState::Blocked,
            Some(
                plan.stop
                    .map_or("prerequisite_unavailable", GoalStop::reason),
            ),
        ))),
        // A first API-only result can legitimately have no saved files. Once
        // a checkpoint exists, an omitted or stale pointer cannot finish work.
        DurableTaskDisposition::Complete
            if current.checkpoint_id.is_none()
                && input.checkpoint_id.is_none()
                && plan.target.is_none() =>
        {
            Ok(Some((DurableTaskState::Done, None)))
        }
        DurableTaskDisposition::Complete
        | DurableTaskDisposition::Continue
        | DurableTaskDisposition::Waiting => resumed(connection, current, plan, input).await,
    }
}

async fn resumed(
    connection: &mut PgConnection,
    current: &Current,
    plan: &PreparedReport,
    input: &af_wire::durable_task::DurableTaskReport,
) -> Result<Option<(DurableTaskState, Option<&'static str>)>> {
    if input.checkpoint_id.as_deref() != current.checkpoint_id.as_ref().map(Uuid7::as_str) {
        return Ok(None);
    }
    let saved = super::checkpoint::CheckpointGuard {
        checkpoint_id: input.checkpoint_id.as_deref(),
        durable_task_id: &current.durable_task_id,
        run_id: &plan.run_id,
        generation: current.generation,
        stop_generation: current.stop_generation,
        covered_input_sequence: current.covered_input_sequence,
        effect_watermark: current.confirmed_effect_watermark,
        head: plan.target.as_ref().map(|target| target.head.as_str()),
    }
    .accepts(connection)
    .await?;
    if !saved {
        return Ok(None);
    }
    if input.disposition == DurableTaskDisposition::Complete {
        return Ok(completion(plan));
    }
    if input.disposition == DurableTaskDisposition::Continue {
        return Ok(Some((DurableTaskState::Ready, None)));
    }
    Ok(plan.open_at_head().map(|(status, target)| {
        if status.wait_settled(target) {
            if status.same_settlement(target, plan.snapshot.dependency.as_ref()) {
                (DurableTaskState::Blocked, Some("wait_already_settled"))
            } else {
                (DurableTaskState::Ready, Some("validation_changed"))
            }
        } else {
            (DurableTaskState::Waiting, Some("validation_pending"))
        }
    }))
}

/// Model confidence cannot override current negative or incomplete evidence.
fn completion(plan: &PreparedReport) -> Option<(DurableTaskState, Option<&'static str>)> {
    use af_wire::durable_task::DurableTaskState::{Blocked, Done, Waiting};
    if plan.target.is_none() {
        return Some((Done, None));
    }
    let (status, _) = plan.open_at_head()?;
    let checks = &status.checks;
    if checks.is_empty() {
        return Some((Blocked, Some("validation_missing")));
    }
    if checks
        .iter()
        .any(|check| check.status == "completed" && check.conclusion.as_deref() != Some("success"))
    {
        return Some((Blocked, Some("validation_failed")));
    }
    if checks.iter().any(|check| check.status != "completed") {
        return Some((Waiting, Some("validation_pending")));
    }
    Some((Done, None))
}
