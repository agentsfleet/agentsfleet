//! Immutable expected-head publication through the existing task/run owner.

mod allocate;
mod read;
mod record;
mod recover;
mod row;

use super::{DurableTaskRefusal, DurableTaskRun, DurableTasks, github::Published};
use crate::{Result, error::ErrorKind};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    DurableTaskEffect, DurableTaskEffectInput, DurableTaskEffectsPage, DurableTaskEffectsQuery,
};

pub(in crate::durable_task) use record::PublicationPermit;

pub(super) async fn publish(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<DurableTaskEffectInput>,
) -> Result<(DurableTaskEffect, bool)> {
    let (effect, replayed) = allocate::reserve(tasks, run, input).await?;
    if replayed {
        return Ok((read::one(tasks, run, &effect.id).await?, true));
    }
    let github = tasks
        .dependencies
        .github
        .as_ref()
        .ok_or(DurableTaskRefusal::InvalidTarget)?;
    let session = match github.publisher(run, input).await {
        Ok(session) => session,
        Err(error) => {
            record::refuse(tasks, &effect).await?;
            return Err(error);
        }
    };
    if let Some(withheld) = session.withheld(input) {
        record::refuse(tasks, &effect).await?;
        let reason = "workflow_permission_withheld";
        return refused(tasks, run, &effect, (reason, withheld.to_owned())).await;
    }
    match session.prepare_tree(effect.target()?, input).await {
        Ok(None) => {}
        Ok(Some(moved)) => {
            record::refuse_moved(tasks, &effect, &moved, "prepared").await?;
            return Err(DurableTaskRefusal::StaleState.into());
        }
        Err(error) => {
            record::refuse(tasks, &effect).await?;
            // The fleet reads a receipt's sentence, and of an error only its code.
            let differs = DurableTaskRefusal::TreeDiffers;
            if matches!(error.kind(), ErrorKind::DurableTaskRefused { reason } if *reason == differs)
            {
                let said = ("tree_differs", differs.detail().to_owned());
                return refused(tasks, run, &effect, said).await;
            }
            return Err(error);
        }
    }
    // This transaction is the committed stop cutoff. No ref request exists
    // before it; a stop after issuance retains an explicit in-flight effect.
    let permit = match record::issue(tasks, run, input, &effect).await {
        Ok(permit) => permit,
        Err(error) => {
            record::refuse(tasks, &effect).await?;
            return Err(error);
        }
    };
    let session = session.with_deadline(permit.deadline());
    settle(tasks, run, &effect, session.publish(permit).await).await
}

/// Records what became of an issued publication and answers its receipt.
async fn settle(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    effect: &row::Effect,
    published: Result<Published>,
) -> Result<(DurableTaskEffect, bool)> {
    match published {
        Ok(Published::Committed(commit)) => record::confirm(tasks, effect, &commit).await?,
        // GitHub refused the change, so nothing was written: the effect is
        // refused, not unknown, and the next publication may run.
        Ok(Published::Moved(moved)) => {
            record::refuse_moved(tasks, effect, &moved, "issued").await?;
        }
        Ok(Published::Stale) => record::refuse_issued(tasks, effect).await?,
        Ok(Published::Refused(said)) => {
            record::refuse_issued(tasks, effect).await?;
            return refused(tasks, run, effect, ("github_refused", said)).await;
        }
        Err(error) => {
            record::unknown(tasks, effect).await?;
            let (effect_id, error_code) = (&effect.id, error.code());
            {
                let event = &"dt_effect_uncertain";
                tracing::warn!(event, %effect_id, %error_code);
            };
        }
    }
    Ok((read::one(tasks, run, &effect.id).await?, false))
}

/// The receipt of a refused publication, saying why: `reason` in the record an
/// operator reads, `refusal` to the fleet.
async fn refused(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    effect: &row::Effect,
    (reason, refusal): (&'static str, String),
) -> Result<(DurableTaskEffect, bool)> {
    let (effect_id, durable_task_id) = (effect.id.as_str(), effect.durable_task_id.as_str());
    tracing::info!(
        event = "dt_effect_refused",
        effect_id,
        durable_task_id,
        reason
    );
    let mut receipt = read::one(tasks, run, &effect.id).await?;
    receipt.refusal = Some(refusal);
    Ok((receipt, false))
}

pub(super) async fn one(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    id: &Uuid7,
) -> Result<DurableTaskEffect> {
    read::one(tasks, run, id).await
}

pub(super) async fn list(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<DurableTaskEffectsQuery>,
) -> Result<DurableTaskEffectsPage> {
    read::list(tasks, run, input).await
}
