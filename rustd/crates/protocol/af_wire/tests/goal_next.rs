//! The one rule runner and daemon read a goal check's answers by.

use std::collections::BTreeMap;

use af_wire::decision::{
    DecisionAnswer, DecisionQuestion, DecisionThreshold, GoalDecisionPolicy, GoalNext, GoalStop,
    NEXT_ACTION, NamedQuestion, NoulCriteria, goal_next,
};

/// New runs use an inclusive 80 percent threshold for every statement.
fn policy() -> GoalDecisionPolicy {
    let threshold = DecisionThreshold {
        probability_bps: 8_000,
        confidence_bps: 7_000,
    };
    GoalDecisionPolicy {
        questions_revision: "dt-goal-v1".to_owned(),
        statement_min_bps: 8_000,
        continue_action: threshold,
        wait: threshold,
    }
}

fn statement() -> Vec<NamedQuestion> {
    vec![NamedQuestion {
        name: "tests_pass".to_owned(),
        question: DecisionQuestion::Noul {
            instructions: "Do the tests pass?".to_owned(),
            criteria: NoulCriteria {
                yes: "the run shows them passing".to_owned(),
                no: "anything else".to_owned(),
            },
        },
    }]
}

/// Answers with the statement at `noul` and `next` picked at `probability`
/// and `confidence`.
fn answers(
    noul: f64,
    next: &str,
    probability: f64,
    confidence: Option<f64>,
) -> BTreeMap<String, DecisionAnswer> {
    BTreeMap::from([
        ("tests_pass".to_owned(), DecisionAnswer::Noul { noul }),
        (
            NEXT_ACTION.to_owned(),
            DecisionAnswer::Choice {
                choice: next.to_owned(),
                confidence,
                probabilities: BTreeMap::from([(next.to_owned(), probability)]),
            },
        ),
    ])
}

fn next(answers: &BTreeMap<String, DecisionAnswer>) -> Option<GoalNext> {
    goal_next(&statement(), answers, &policy())
}

#[test]
fn held_statements_complete_whatever_the_next_action_says() {
    assert_eq!(
        next(&answers(0.80, "BLOCKED", 0.99, Some(0.99))),
        Some(GoalNext::Complete)
    );
    assert_eq!(
        next(&answers(0.7999, "DONE", 0.99, Some(0.99))),
        Some(GoalNext::Continue)
    );
}

#[test]
fn blocked_with_a_statement_unmet_is_a_judged_block_and_done_continues() {
    assert_eq!(
        next(&answers(0.2, "BLOCKED", 0.51, Some(0.05))),
        Some(GoalNext::Stopped(GoalStop::Blocked)),
    );
    assert_eq!(
        next(&answers(0.2, "DONE", 0.51, Some(0.05))),
        Some(GoalNext::Continue),
    );
}

#[test]
fn continue_and_wait_go_on_at_any_finite_confidence() {
    for (pick, probability, confidence, expected) in [
        ("CONTINUE", 0.78, 0.71, GoalNext::Continue),
        ("CONTINUE", 0.93, 0.69, GoalNext::Continue),
        ("CONTINUE", 0.51, 0.05, GoalNext::Continue),
        ("WAIT", 0.78, 0.91, GoalNext::Waiting),
        ("WAIT", 0.51, 0.05, GoalNext::Waiting),
    ] {
        assert_eq!(
            next(&answers(0.2, pick, probability, Some(confidence))),
            Some(expected),
            "{pick} {probability} {confidence}"
        );
    }
}

#[test]
fn a_continue_or_wait_clearing_its_threshold_goes_on() {
    assert_eq!(
        next(&answers(0.2, "CONTINUE", 0.93, Some(0.91))),
        Some(GoalNext::Continue)
    );
    assert_eq!(
        next(&answers(0.2, "WAIT", 0.80, Some(0.70))),
        Some(GoalNext::Waiting)
    );
}

#[test]
fn an_unknown_choice_or_a_missing_or_non_finite_number_says_nothing() {
    for unusable in [
        answers(0.2, "ESCALATE", 0.99, Some(0.99)),
        answers(0.2, "BLOCKED", 0.99, None),
        answers(0.2, "CONTINUE", f64::NAN, Some(0.99)),
        answers(0.2, "BLOCKED", 0.99, Some(f64::INFINITY)),
        BTreeMap::from([("tests_pass".to_owned(), DecisionAnswer::Noul { noul: 0.2 })]),
    ] {
        assert_eq!(next(&unusable), None, "{unusable:?}");
    }
}

#[test]
fn a_choice_missing_from_its_own_distribution_says_nothing() {
    let mut picked = answers(0.2, "BLOCKED", 0.99, Some(0.99));
    if let Some(DecisionAnswer::Choice { probabilities, .. }) = picked.get_mut(NEXT_ACTION) {
        probabilities.clear();
    }
    assert_eq!(next(&picked), None);
}

#[test]
fn each_stop_is_logged_with_its_own_reason() {
    assert_eq!(GoalStop::Blocked.reason(), "goal_blocked");
    assert_eq!(GoalStop::Uncertain.reason(), "goal_uncertain");
}
