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
    decision::{DecisionAnswer, DecisionThreshold, GoalNext, GoalStop, goal_next, statements_hold},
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
    let Some(row::Payload {
        request,
        result: Some(Json(DecisionReceipt::Provider { result })),
    }) = row::payload(connection, id).await?
    else {
        return Err(DurableTaskRefusal::DecisionUnavailable.into());
    };
    let Some(answers) = semantic::answered(&call, &request.0, &result).cloned() else {
        return Err(DurableTaskRefusal::StaleState.into());
    };
    if !semantic::current_on(connection, &call).await? {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(Answered { call, answers })
}

pub(super) fn choice<'a>(
    answers: &'a BTreeMap<String, DecisionAnswer>,
    name: &str,
    threshold: DecisionThreshold,
) -> Result<&'a str> {
    let Some(DecisionAnswer::Choice {
        choice,
        confidence: Some(confidence),
        probabilities,
    }) = answers.get(name)
    else {
        return Err(DurableTaskRefusal::InputAmbiguous.into());
    };
    if !confidence.is_finite()
        || *confidence < f64::from(threshold.confidence_bps) / 10_000.0
        || !probabilities.get(choice).is_some_and(|probability| {
            probability.is_finite()
                && *probability >= f64::from(threshold.probability_bps) / 10_000.0
        })
    {
        return Err(DurableTaskRefusal::InputAmbiguous.into());
    }
    Ok(choice)
}

/// A native report accepts only its recorded goal call and reviewed thresholds:
/// a completion by the call's statements alone, a wait or a continuation by its
/// next action, and a stop by the cause the call's answers give. A `Blocked`
/// naming no call is a failed save, accepted with no cause.
pub(in crate::durable_task) async fn goal(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    input: &af_wire::durable_task::DurableTaskReport,
    task: &af_wire::durable_task::DurableTaskContext<'_>,
) -> Result<Option<GoalStop>> {
    use af_wire::{decision::GoalDecisionPolicy, durable_task::DurableTaskDisposition};
    type Threshold = fn(&GoalDecisionPolicy) -> DecisionThreshold;
    let next: Option<(&str, Threshold)> = match input.disposition {
        DurableTaskDisposition::Blocked | DurableTaskDisposition::Continue
            if input.decision_call_id.is_none() =>
        {
            return Ok(None);
        }
        DurableTaskDisposition::Blocked => {
            return stop(connection, run, input, task).await.map(Some);
        }
        DurableTaskDisposition::Complete => None,
        DurableTaskDisposition::Waiting => Some(("WAIT", |policy| policy.wait)),
        DurableTaskDisposition::Continue => Some(("CONTINUE", |policy| policy.continue_action)),
    };
    let evaluated = recorded(connection, run, input, task).await?;
    let policy = &evaluated.call.profile_snapshot.goal;
    let authorized = match next {
        None => statements_hold(
            &task.questions,
            &evaluated.answers,
            policy.statement_min_bps,
        ),
        Some((action, threshold)) => {
            choice(&evaluated.answers, "next_action", threshold(policy))? == action
        }
    };
    if !authorized {
        return Err(DurableTaskRefusal::InputAmbiguous.into());
    }
    Ok(None)
}

/// The cause of a judged stop, read from its recorded call by the rule the
/// runner reported it by. A record that holds the statements, clears a
/// `CONTINUE` or `WAIT`, or says nothing usable refuses the stop.
async fn stop(
    connection: &mut PgConnection,
    run: DurableTaskRun<'_>,
    input: &af_wire::durable_task::DurableTaskReport,
    task: &af_wire::durable_task::DurableTaskContext<'_>,
) -> Result<GoalStop> {
    let evaluated = recorded(connection, run, input, task).await?;
    let policy = &evaluated.call.profile_snapshot.goal;
    match goal_next(&task.questions, &evaluated.answers, policy) {
        Some(GoalNext::Stopped(stop)) => Ok(stop),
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
