//! Goal judgments follow completed root action groups and retain native proofs.
//!
//! The decision model judges the task's own completion statements
//! (`questions`) and the next action; it neither starts a task nor links a
//! message to one. The statements alone decide done; the next action decides
//! only whether unfinished work waits or continues.

use std::collections::BTreeMap;

use super::{PreparedDurableTask, identity, unavailable, version};
use crate::Result;
use af_wire::{
    decision::{
        DecisionAnswer, DecisionAssignment, DecisionOutcome, DecisionThreshold, statements_hold,
    },
    durable_task::{
        DecisionAssessment, DecisionCallState, DecisionRecordDisposition, DecisionReservationInput,
        DurableTaskDisposition, DurableTaskReport,
    },
};
use afr_tools::RunVerbs;
use afr_tools::verbs::DecisionEvaluation;

pub(crate) async fn assess(
    prepared: &PreparedDurableTask,
    assignment: &DecisionAssignment,
    verbs: &dyn RunVerbs,
    fence: u64,
    evidence: serde_json::Value,
) -> Result<DurableTaskReport> {
    let task = prepared
        .inputs
        .current_durable_task
        .as_ref()
        .ok_or_else(unavailable)?;
    let evaluated = verbs
        .durable_task_decision(DecisionReservationInput {
            operation_id: identity()?,
            fencing_token: fence,
            source_turn_id: prepared.inputs.source_turn_id.clone(),
            assessment: DecisionAssessment::Goal {
                action_group_id: identity()?,
            },
            durable_task: Some(version(task)),
            retry_of: None,
            evidence,
        })
        .await
        .map_err(crate::decision::native)?;
    let answers = answers(&evaluated)?;
    let disposition =
        if statements_hold(&task.questions, answers, assignment.goal.statement_min_bps) {
            DurableTaskDisposition::Complete
        } else {
            let Some(DecisionAnswer::Choice {
                choice: next,
                confidence,
                probabilities,
            }) = answers.get("next_action")
            else {
                return Err(unavailable());
            };
            // Native goals have one Noul per statement and a fixed next-action choice.
            // Record the numerical reason even when no report can be authorized.
            let lowest_statement_score = answers
                .values()
                .filter_map(|answer| match answer {
                    DecisionAnswer::Noul { noul } => Some(*noul),
                    _ => None,
                })
                .reduce(f64::min);
            let next_action = match next.as_str() {
                "CONTINUE" | "WAIT" | "DONE" | "BLOCKED" => next.as_str(),
                _ => "unknown",
            };
            let event = "task_goal_statements_unmet";
            let decision_call_id = evaluated.call_id.as_str();
            let statement_min_bps = assignment.goal.statement_min_bps;
            let next_action_confidence = *confidence;
            let next_action_probability = probabilities.get(next).copied();
            tracing::info!(
                event,
                decision_call_id,
                lowest_statement_score,
                statement_min_bps,
                next_action,
                next_action_confidence,
                next_action_probability,
            );
            // A next action the check is unsure of, `DONE` without its
            // statements, `BLOCKED` or anything else asks the person: the task
            // blocks with a question rather than stopping without a report.
            match next.as_str() {
                "WAIT" if choice(answers, "next_action", assignment.goal.wait).is_ok() => {
                    DurableTaskDisposition::Waiting
                }
                "CONTINUE"
                    if choice(answers, "next_action", assignment.goal.continue_action).is_ok() =>
                {
                    DurableTaskDisposition::Continue
                }
                _ => DurableTaskDisposition::Blocked,
            }
        };
    Ok(DurableTaskReport {
        durable_task: version(task),
        disposition,
        decision_call_id: Some(evaluated.call_id),
        checkpoint_id: None,
        covered_input_sequence: task.covered_input_sequence,
        effect_watermark: task.confirmed_effect_watermark,
    })
}

/// The current, known answers of `evaluation`; a call still unknown, a
/// superseded record, a refusal or an invalid reply answers nothing.
fn answers(evaluation: &DecisionEvaluation) -> Result<&BTreeMap<String, DecisionAnswer>> {
    let recorded = evaluation.recorded.as_ref().ok_or_else(unavailable)?;
    if evaluation.state != DecisionCallState::Known
        || recorded.disposition != DecisionRecordDisposition::Current
    {
        return Err(unavailable());
    }
    match &recorded.result.result {
        DecisionOutcome::Answered { answers } => Ok(answers),
        DecisionOutcome::Refused | DecisionOutcome::Invalid { .. } => Err(unavailable()),
    }
}

/// The choice `name` answered, when its confidence and its own probability
/// both clear `threshold`.
fn choice<'a>(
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
        return Err(unavailable());
    };
    if !confidence.is_finite()
        || *confidence < f64::from(threshold.confidence_bps) / 10_000.0
        || !probabilities.get(choice).is_some_and(|probability| {
            probability.is_finite()
                && *probability >= f64::from(threshold.probability_bps) / 10_000.0
        })
    {
        return Err(unavailable());
    }
    Ok(choice)
}
