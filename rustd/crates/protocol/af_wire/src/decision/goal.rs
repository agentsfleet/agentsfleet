//! What a goal check's recorded answers ask of a task.
//!
//! The runner reports by this rule and the daemon authorizes by it, so a
//! report the runner derived from a recorded answer is never refused as forged.

use std::collections::BTreeMap;

use super::{DecisionAnswer, GoalDecisionPolicy, NamedQuestion, statements_hold};

/// The goal check's own next-action question.
pub const NEXT_ACTION: &str = "next_action";

/// What a goal check's answers ask of a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalNext {
    /// Every completion statement holds.
    Complete,
    /// The check picked `WAIT`.
    Waiting,
    /// The check picked `CONTINUE`, or `DONE` while a statement is unmet.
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
    /// Two distinct action groups left the same completion statements unmet.
    NoProgress,
}

impl GoalStop {
    /// The settle reason this stop is logged with.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Blocked => "goal_blocked",
            Self::Uncertain => "goal_uncertain",
            Self::NoProgress => "goal_no_progress",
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
    match choice.as_str() {
        // Explicit picks proceed without halting on confidence thresholds:
        // `BLOCKED` stops the task at any confidence; `CONTINUE`, `WAIT`, and
        // `DONE` (while a completion statement is still unmet) go on directly.
        "BLOCKED" => Some(GoalNext::Stopped(GoalStop::Blocked)),
        "DONE" | "CONTINUE" => Some(GoalNext::Continue),
        "WAIT" => Some(GoalNext::Waiting),
        _ => None,
    }
}
