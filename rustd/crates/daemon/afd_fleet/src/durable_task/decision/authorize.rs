//! Accounted current answers still pass reviewed thresholds and native targets.

use super::{
    row::{self, Call},
    semantic,
};
use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTaskRun},
};
use af_core::id::Uuid7;
use af_wire::{
    decision::{DecisionAnswer, GoalNext, GoalStop, goal_next},
    durable_task::{DecisionAssessment, DecisionReceipt},
};
use sqlx::{PgConnection, types::Json};
use std::collections::BTreeMap;

pub(super) struct Answered {
    pub call: Call,
    pub answers: BTreeMap<String, DecisionAnswer>,
}

pub(super) async fn load(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    id: &Uuid7,
) -> Result<Answered> {
    let call = row::read_on(connection, id)
        .await?
        .ok_or(DurableTaskRefusal::NotFound)?;
    if !call.owned_by(run) || !call.accounted || !call.issued {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    // Only a provider's answers authorize: an erased payload, or a receipt that
    // proved nothing was sent, leaves the decision unavailable.
    let Some(row::PayloadQuestions {
        questions,
        result: Some(Json(DecisionReceipt::Provider { result })),
    }) = row::payload_questions(connection, id).await?
    else {
        return Err(DurableTaskRefusal::DecisionUnavailable.into());
    };
    let Some(answers) = semantic::answered(&questions.0, &result).cloned() else {
        return Err(DurableTaskRefusal::StaleState.into());
    };
    if !semantic::current_on(connection, &call).await? {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(Answered { call, answers })
}

/// A native report accepts only its recorded goal call, read by the rule the
/// runner reported by: the call's answers must ask for the reported
/// disposition. A repeated unmet set can also justify a conservative stop. A `Blocked` naming no
/// call is a failed save; it and a `Continue` naming none carry no answer to
/// read, so both are accepted with no cause.
pub(in crate::durable_task) async fn goal(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    input: &af_wire::durable_task::DurableTaskReport,
    task: &af_wire::durable_task::DurableTaskContext<'_>,
) -> Result<Option<GoalStop>> {
    use af_wire::durable_task::DurableTaskDisposition as Reported;
    if input.decision_call_id.is_none()
        && matches!(input.disposition, Reported::Blocked | Reported::Continue)
    {
        return Ok(None);
    }
    let evaluated = recorded(connection, run, input, task).await?;
    let policy = &evaluated.call.profile_snapshot.goal;
    match (
        input.disposition,
        goal_next(&task.questions, &evaluated.answers, policy),
    ) {
        (Reported::Complete, Some(GoalNext::Complete))
        | (Reported::Waiting, Some(GoalNext::Waiting))
        | (Reported::Continue, Some(GoalNext::Continue)) => Ok(None),
        (Reported::Blocked, Some(GoalNext::Stopped(stop))) => Ok(Some(stop)),
        (Reported::Blocked, Some(GoalNext::Continue)) => {
            repeated(connection, run, task, &evaluated).await?;
            Ok(Some(GoalStop::NoProgress))
        }
        _ => Err(DurableTaskRefusal::InputAmbiguous.into()),
    }
}

/// The goal call `input` names, recorded for this run and this version of the task.
async fn recorded(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    input: &af_wire::durable_task::DurableTaskReport,
    task: &af_wire::durable_task::DurableTaskContext<'_>,
) -> Result<Answered> {
    let evaluated = load(
        connection,
        run,
        &crate::durable_task::guard::wire(
            input
                .decision_call_id
                .as_deref()
                .ok_or(DurableTaskRefusal::DecisionUnavailable)?,
        )?,
    )
    .await?;
    if !matches!(
        evaluated.call.context_snapshot.assessment,
        DecisionAssessment::Goal { .. }
    ) || evaluated.call.context_snapshot.execution.as_ref()
        != super::context::DurableTaskStamp::of(task).as_ref()
    {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(evaluated)
}

/// A runner may stop for a repeat only after two distinct, accounted groups
/// at the same version. A retry, new input or published change breaks the pair.
async fn repeated(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    task: &af_wire::durable_task::DurableTaskContext<'_>,
    last: &Answered,
) -> Result<()> {
    use af_wire::decision::unmet_statements;
    let call = &last.call;
    let id: Uuid7 = sqlx::query_scalar(include_str!("previous_goal.sql"))
        .bind(run.run_id)
        .bind(&call.purpose)
        .bind(call.usage_sequence)
        .bind(af_wire::durable_task::DecisionCallState::Known.as_str())
        .fetch_optional(&mut *connection)
        .await
        .map_err(crate::error::query("read the preceding goal check"))?
        .ok_or(DurableTaskRefusal::InputAmbiguous)?;
    let previous = load(connection, run, &id).await?;
    let policy = &call.profile_snapshot.goal;
    let threshold = policy.statement_min_bps;
    if previous.call.action_group_id == call.action_group_id
        || previous.call.context_snapshot.execution != call.context_snapshot.execution
        || !matches!(
            previous.call.context_snapshot.assessment,
            DecisionAssessment::Goal { .. }
        )
        || goal_next(&task.questions, &previous.answers, policy) != Some(GoalNext::Continue)
        || unmet_statements(&task.questions, &previous.answers, threshold)
            != unmet_statements(&task.questions, &last.answers, threshold)
    {
        return Err(DurableTaskRefusal::InputAmbiguous.into());
    }
    Ok(())
}
