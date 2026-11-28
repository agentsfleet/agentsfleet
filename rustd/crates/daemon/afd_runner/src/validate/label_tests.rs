//! Enrolment and the operator's runner edit share one label rule.
//!
//! Each case runs the same list through both writers and asserts they agree,
//! so a rule that moved on one side alone fails here by name.

#![expect(
    clippy::expect_used,
    reason = "a proved label set is a fixture precondition"
)]

use af_wire::runner::{NetworkPolicy, SandboxTier};

use super::*;

fn owned(labels: &[&str]) -> Vec<Cow<'static, str>> {
    labels
        .iter()
        .map(|label| Cow::Owned((*label).to_owned()))
        .collect()
}

fn enrolment(labels: Vec<Cow<'static, str>>) -> RegisterRequest<'static> {
    RegisterRequest {
        host_id: Cow::Borrowed("runner.example"),
        assigned_policy: AssignedPolicy {
            durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::AllowAll,
            registry_allowlist: Vec::new(),
            worker_count: 1,
            extra_binds: Vec::new(),
        },
        labels,
    }
}

/// What each writer stores for `given`, or the sentence each refuses it with.
fn both(given: &[Cow<'static, str>]) -> (Result<Vec<String>>, Result<Vec<String>>) {
    let stored = |labels: Vec<Cow<'_, str>>| labels.into_iter().map(Cow::into_owned).collect();
    let enrolled =
        registration(&enrolment(given.to_vec())).map(|stored_row| stored(stored_row.labels));
    let replaced = labels(given).map(stored);
    (enrolled, replaced)
}

fn refusal(result: &Result<Vec<String>>) -> Option<&'static str> {
    result.as_ref().err().map(crate::Error::detail)
}

#[test]
fn a_repeated_label_collapses_to_its_first_position_on_both_writers() {
    let given = owned(&["gpu", "linux", "gpu", "arm64", "linux"]);
    let (enrolled, replaced) = both(&given);
    let expected = vec!["gpu".to_owned(), "linux".to_owned(), "arm64".to_owned()];

    assert_eq!(enrolled.expect("enrolment accepts repeats"), expected);
    assert_eq!(replaced.expect("replacement accepts repeats"), expected);
}

#[test]
fn labels_differing_only_in_case_are_distinct() {
    // Byte equality, not a folded one: `required_tags <@ labels` compares
    // bytes, so folding here would place work a host cannot match.
    let (enrolled, replaced) = both(&owned(&["GPU", "gpu"]));
    let expected = vec!["GPU".to_owned(), "gpu".to_owned()];
    assert_eq!(enrolled.expect("case is significant"), expected);
    assert_eq!(replaced.expect("case is significant"), expected);
}

#[test]
fn many_labels_are_legal_and_stored_once_each() {
    let repeated = vec![Cow::Borrowed("gpu"); 64];
    let (enrolled, replaced) = both(&repeated);
    assert_eq!(enrolled.expect("a long list is legal").len(), 1);
    assert_eq!(replaced.expect("a long list is legal").len(), 1);

    let distinct: Vec<Cow<'static, str>> = (0..64)
        .map(|index| Cow::Owned(format!("l{index}")))
        .collect();
    let (enrolled, replaced) = both(&distinct);
    assert_eq!(enrolled.expect("distinct labels").len(), 64);
    assert_eq!(replaced.expect("distinct labels").len(), 64);
}

#[test]
fn an_over_long_label_is_refused_with_the_enrolment_sentence() {
    let at_edge = vec![Cow::Owned("€".repeat(TEXT_MAX_CHARS))];
    let (enrolled, replaced) = both(&at_edge);
    assert!(
        enrolled.is_ok() && replaced.is_ok(),
        "the edge itself is legal, counted in characters"
    );

    let (enrolled, replaced) = both(&[Cow::Owned("l".repeat(TEXT_MAX_CHARS + 1))]);
    assert_eq!(refusal(&enrolled), Some(DETAIL_LABELS));
    assert_eq!(refusal(&replaced), Some(DETAIL_LABELS));
}

#[test]
fn an_empty_label_is_treated_alike_by_both_writers() {
    // Enrolment has never refused an empty label; the replacement inherits
    // that rather than inventing a stricter rule of its own.
    let (enrolled, replaced) = both(&owned(&["", "gpu", ""]));
    let expected = vec![String::new(), "gpu".to_owned()];
    assert_eq!(enrolled.expect("enrolment's rule"), expected);
    assert_eq!(replaced.expect("the same rule"), expected);
}

#[test]
fn an_empty_set_clears_every_label() {
    let (enrolled, replaced) = both(&[]);
    assert_eq!(enrolled.expect("no labels is legal"), Vec::<String>::new());
    assert_eq!(replaced.expect("no labels is legal"), Vec::<String>::new());
}
