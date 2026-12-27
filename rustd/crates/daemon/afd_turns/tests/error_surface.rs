//! Turn intake errors keep their registry codes, caller sentences, and source chains.

#![cfg(feature = "test-util")]

use af_core::test_util::error_surface::{Expect, grade, grade_sentences};

use afd_turns::error::one_of_each_kind;

/// How many carry a `source()` — the chain an operator follows to the cause.
/// Five: a lock or statement timeout keeps its cause.
const WITH_SOURCE: usize = 5;
/// How many distinct registry codes the kinds report between them. Six: the
/// three internal codes, a missing fleet (`UZ-AGT-009`), a fleet that takes
/// no work (`UZ-AGT-012`), and an unstored or foreign upload (`UZ-REQ-001`),
/// which are the ledger's refusals.
const DISTINCT_CODES: usize = 6;
/// How many sentences a caller can be handed: the three shared ones and the
/// three refusals'.
const SENTENCES: usize = 6;
/// The kinds a caller retries: an outage, capacity, and a statement that gave
/// up waiting under the login's bounds.
const RETRYABLE: usize = 4;

/// Everything every error surface owes, graded once by
/// `af_core::test_util::error_surface`: registered codes, `[CODE] message`
/// rendering, no kind repeating its cause, and the measured counts above.
#[test]
fn the_error_surface_holds() {
    grade(
        &one_of_each_kind(),
        Expect {
            with_source: WITH_SOURCE,
            distinct_codes: DISTINCT_CODES,
        },
    );
}

/// The caller-facing vocabulary: present, uncoded, and exactly [`SENTENCES`].
#[test]
fn the_caller_facing_sentences_hold() {
    let samples = one_of_each_kind();
    grade_sentences(
        samples
            .iter()
            .map(|(label, error)| (*label, error.detail())),
        SENTENCES,
    );
}

/// Each predicate answers for every kind, for exactly the measured set.
///
/// Pinned by count rather than by membership so that the test DISAGREES with a
/// change to a predicate instead of following it. A predicate that silently
/// widened would route a refusal to a retry, or a retry to a refusal.
#[test]
fn each_predicate_answers_for_exactly_the_kinds_it_owns() {
    let is_datastore_unavailable: Vec<&str> = one_of_each_kind()
        .iter()
        .filter(|(_, error)| error.is_datastore_unavailable())
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        is_datastore_unavailable.len(),
        RETRYABLE,
        "`is_datastore_unavailable` now answers for {is_datastore_unavailable:?}, not {RETRYABLE} kinds"
    );

    let is_over_capacity: Vec<&str> = one_of_each_kind()
        .iter()
        .filter(|(_, error)| error.is_over_capacity())
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        is_over_capacity.len(),
        2,
        "`is_over_capacity` now answers for {is_over_capacity:?}, not 2 kinds"
    );
}
