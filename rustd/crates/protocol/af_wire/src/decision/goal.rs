//! What a goal check's recorded answers ask of a task.
//!
//! The runner reports by this rule and the daemon authorizes by it, so a
//! report the runner derived from a recorded answer is never refused as forged.

use std::collections::BTreeMap;

use super::{
    DecisionAnswer, DecisionThreshold, GoalDecisionPolicy, NamedQuestion, statements_hold,
};

/// The goal check's own next-action question.
pub const NEXT_ACTION: &str = "next_action";

/// What a goal check's answers ask of a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalNext {
    /// Every completion statement holds.
    Complete,
    /// `WAIT` cleared its threshold.
    Waiting,
    /// `CONTINUE` cleared its threshold.
    Continue,
    /// The check stopped the task, for `stop`.
    Stopped(GoalStop),
}

/// Why a goal check stopped a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalStop {
    /// The check picked `BLOCKED`.
    Blocked,
    /// A `CONTINUE` or `WAIT` missed its threshold.
    Uncertain,
}

impl GoalStop {
    /// The settle reason this stop is logged with.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Blocked => "goal_blocked",
            Self::Uncertain => "goal_uncertain",
        }
    }
}

/// What `answers` ask of a task whose completion statements are `questions`.
///
/// `None` when the answers say nothing usable: no next action when a
/// statement is unmet, an unknown choice, or a missing or non-finite
/// confidence or probability.
#[must_use]
pub fn goal_next(
    questions: &[NamedQuestion],
    answers: &BTreeMap<String, DecisionAnswer>,
    policy: &GoalDecisionPolicy,
) -> Option<GoalNext> {
    if statements_hold(questions, answers, policy.statement_min_bps) {
        return Some(GoalNext::Complete);
    }
    let Some(DecisionAnswer::Choice {
        choice,
        confidence: Some(confidence),
        probabilities,
    }) = answers.get(NEXT_ACTION)
    else {
        return None;
    };
    let probability = probabilities.get(choice).copied()?;
    if !confidence.is_finite() || !probability.is_finite() {
        return None;
    }
    let (next, threshold) = match choice.as_str() {
        // The policy holds no `BLOCKED` threshold: the check's pick stops the
        // task at any confidence. If the checker picks `DONE` while a
        // completion statement is still unmet, hand the task back for another
        // slice instead of hard-blocking the person.
        "BLOCKED" => return Some(GoalNext::Stopped(GoalStop::Blocked)),
        "DONE" => return Some(GoalNext::Continue),
        "WAIT" => (GoalNext::Waiting, policy.wait),
        "CONTINUE" => (GoalNext::Continue, policy.continue_action),
        _ => return None,
    };
    Some(if clears(*confidence, probability, threshold) {
        next
    } else {
        GoalNext::Stopped(GoalStop::Uncertain)
    })
}

fn clears(confidence: f64, probability: f64, threshold: DecisionThreshold) -> bool {
    confidence >= f64::from(threshold.confidence_bps) / 10_000.0
        && probability >= f64::from(threshold.probability_bps) / 10_000.0
}
