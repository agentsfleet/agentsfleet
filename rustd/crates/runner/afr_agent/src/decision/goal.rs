//! Goal judgments follow completed root action groups and retain native proofs.
//!
//! The decision model judges the task's own completion statements
//! (`questions`) and the next action; it neither starts a task nor links a
//! message to one. The statements alone decide done; the next action decides
//! whether unfinished work waits, continues or stops, and why it stops, read by
//! `af_wire::decision::goal_next`.

use std::collections::BTreeMap;

use super::{PreparedDurableTask, identity, unanswered, unavailable, unreadable, version};
use crate::Result;
use af_wire::{
    decision::{
        DecisionAnswer, DecisionAssignment, DecisionOutcome, GoalNext, NEXT_ACTION, goal_next,
    },
    durable_task::{
        DecisionAssessment, DecisionCallState, DecisionRecordDisposition, DecisionReservationInput,
        DurableTaskDisposition, DurableTaskReport,
    },
};
use afr_tools::RunVerbs;
use afr_tools::verbs::DecisionEvaluation;

/// A goal check's report, what the check asked of the task, and which
/// completion statements did not hold.
pub(crate) struct Judged {
    pub report: DurableTaskReport,
    pub next: GoalNext,
    pub unmet: Vec<String>,
}

pub(crate) async fn assess(
    prepared: &PreparedDurableTask,
    assignment: &DecisionAssignment,
    verbs: &dyn RunVerbs,
    fence: u64,
    evidence: serde_json::Value,
) -> Result<Judged> {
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
    let next = goal_next(&task.questions, answers, &assignment.goal);
    let unmet = unmet_statements(&task.questions, answers, assignment.goal.statement_min_bps);
    if next != Some(GoalNext::Complete) {
        log_unmet(
            answers,
            &evaluated.call_id,
            assignment.goal.statement_min_bps,
        );
    }
    let next = next.ok_or_else(unreadable)?;
    Ok(Judged {
        report: DurableTaskReport {
            durable_task: version(task),
            disposition: disposition(next),
            decision_call_id: Some(evaluated.call_id),
            checkpoint_id: None,
            covered_input_sequence: task.covered_input_sequence,
            effect_watermark: task.confirmed_effect_watermark,
        },
        next,
        unmet,
    })
}

/// The disposition the runner reports for what the check asked; every stop
/// reports `Blocked`, and the daemon reads its cause from the recorded call.
const fn disposition(next: GoalNext) -> DurableTaskDisposition {
    match next {
        GoalNext::Complete => DurableTaskDisposition::Complete,
        GoalNext::Waiting => DurableTaskDisposition::Waiting,
        GoalNext::Continue => DurableTaskDisposition::Continue,
        GoalNext::Stopped(_) => DurableTaskDisposition::Blocked,
    }
}

/// Sorted names of completion statements that did not meet `min_bps`.
fn unmet_statements(
    questions: &[af_wire::decision::NamedQuestion],
    answers: &BTreeMap<String, DecisionAnswer>,
    min_bps: u16,
) -> Vec<String> {
    let mut unmet: Vec<String> = questions
        .iter()
        .filter(|question| {
            !matches!(answers.get(&question.name), Some(DecisionAnswer::Noul { noul })
                if noul.is_finite() && *noul >= f64::from(min_bps) / 10_000.0)
        })
        .map(|question| question.name.clone())
        .collect();
    unmet.sort();
    unmet
}

/// Records why a check left statements unmet, even when its answer
/// authorizes no report.
fn log_unmet(
    answers: &BTreeMap<String, DecisionAnswer>,
    decision_call_id: &str,
    statement_min_bps: u16,
) {
    // Native goals have one Noul per statement and a fixed next-action choice.
    let lowest_statement_score = answers
        .values()
        .filter_map(|answer| match answer {
            DecisionAnswer::Noul { noul } => Some(*noul),
            _ => None,
        })
        .reduce(f64::min);
    let (next_action, next_action_confidence, next_action_probability) =
        match answers.get(NEXT_ACTION) {
            Some(DecisionAnswer::Choice {
                choice,
                confidence,
                probabilities,
            }) => (
                match choice.as_str() {
                    "CONTINUE" | "WAIT" | "DONE" | "BLOCKED" => choice.as_str(),
                    _ => "unknown",
                },
                *confidence,
                probabilities.get(choice).copied(),
            ),
            _ => ("unknown", None, None),
        };
    tracing::info!(
        event = "task_goal_statements_unmet",
        decision_call_id,
        lowest_statement_score,
        statement_min_bps,
        next_action,
        next_action_confidence,
        next_action_probability,
    );
}

/// The current, known answers of `evaluation`. A call without them says why
/// when this run made it; a superseded record, a refusal or an invalid reply is
/// an answer that cannot be used.
fn answers(evaluation: &DecisionEvaluation) -> Result<&BTreeMap<String, DecisionAnswer>> {
    match evaluation.state {
        DecisionCallState::Known => {}
        // Another worker's call, which left this run no reason.
        DecisionCallState::NotSent if evaluation.failure.is_none() => return Err(unavailable()),
        _unanswered => return Err(unanswered(evaluation.failure.clone())),
    }
    let recorded = evaluation.recorded.as_ref().ok_or_else(unreadable)?;
    if recorded.disposition != DecisionRecordDisposition::Current {
        return Err(unreadable());
    }
    match &recorded.result.result {
        DecisionOutcome::Answered { answers } => Ok(answers),
        DecisionOutcome::Refused | DecisionOutcome::Invalid { .. } => Err(unreadable()),
    }
}
