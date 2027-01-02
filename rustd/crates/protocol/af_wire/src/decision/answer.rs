//! Common answer invariants are independent of any model's threshold policy.

use std::collections::BTreeMap;

use super::{DecisionAnswer, DecisionQuestion, NamedQuestion};

/// Provider-rounded probability totals may differ by at most one ten-thousandth.
const ROUNDING_TOLERANCE: f64 = 0.0001;

/// Whether a goal check's completion statements hold.
///
/// The task has some, and each one's Noul answer is finite and at least
/// `min_bps` basis points. The runner reports a completion by this rule and
/// the daemon authorizes it.
#[must_use]
pub fn statements_hold(
    questions: &[NamedQuestion],
    answers: &BTreeMap<String, DecisionAnswer>,
    min_bps: u16,
) -> bool {
    !questions.is_empty()
        && questions
            .iter()
            .all(|question| holds(answers.get(&question.name), min_bps))
}

fn holds(answer: Option<&DecisionAnswer>, min_bps: u16) -> bool {
    matches!(answer, Some(DecisionAnswer::Noul { noul })
        if noul.is_finite() && *noul >= f64::from(min_bps) / 10_000.0)
}

/// Stable statement names below the same threshold used for completion.
/// Both sides compare these names across consecutive goal checks.
#[must_use]
pub fn unmet_statements(
    questions: &[NamedQuestion],
    answers: &BTreeMap<String, DecisionAnswer>,
    min_bps: u16,
) -> Vec<String> {
    let mut unmet: Vec<_> = questions
        .iter()
        .filter(|question| !holds(answers.get(&question.name), min_bps))
        .map(|question| question.name.clone())
        .collect();
    unmet.sort();
    unmet
}

/// Checks the complete typed distribution against its accepted question.
/// This validates evidence shape; it grants no authority or completion.
#[must_use]
pub fn answer_matches(question: &DecisionQuestion, answer: &DecisionAnswer) -> bool {
    match (question, answer) {
        (DecisionQuestion::Noul { .. }, DecisionAnswer::Noul { noul }) => probability(*noul),
        (
            DecisionQuestion::Choice { options, .. },
            DecisionAnswer::Choice {
                choice,
                confidence,
                probabilities,
            },
        ) => {
            let Some(selected) = probabilities.get(choice) else {
                return false;
            };
            probabilities.len() == options.len()
                && options
                    .iter()
                    .all(|option| probabilities.contains_key(&option.value))
                && distribution(probabilities.values().copied())
                && probabilities.values().all(|value| value <= selected)
                && confidence.is_none_or(probability)
        }
        (
            DecisionQuestion::Score { levels, .. },
            DecisionAnswer::Score {
                score,
                confidence,
                probabilities,
            },
        ) => {
            score_distribution(levels.len(), *score, probabilities)
                && confidence.is_none_or(probability)
        }
        _ => false,
    }
}

fn probability(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn distribution(probabilities: impl Iterator<Item = f64>) -> bool {
    let mut total = 0.0;
    for value in probabilities {
        if !probability(value) {
            return false;
        }
        total += value;
    }
    (total - 1.0).abs() <= ROUNDING_TOLERANCE
}

fn score_distribution(levels: usize, score: f64, probabilities: &BTreeMap<u32, f64>) -> bool {
    if probabilities.len() != levels
        || !score.is_finite()
        || !distribution(probabilities.values().copied())
    {
        return false;
    }
    let mut expected = 0.0;
    for ((&index, &probability), expected_index) in probabilities.iter().zip(0_u32..) {
        if index != expected_index {
            return false;
        }
        expected += f64::from(index) * probability;
    }
    (score - expected).abs() <= ROUNDING_TOLERANCE
}
