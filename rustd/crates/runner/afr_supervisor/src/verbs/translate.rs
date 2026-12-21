//! Translating control-plane outcomes into tool-layer answers and refusals.

use af_wire::access_verb::{AccessOutcome, AccessRequested};
use afr_tools::Unanswered;
use afr_tools::verbs::AccessAnswer;

/// What an access request did: a 201 raised a card for this run's turn; a
/// 200 found the fleet's approved grant covering it, or, naming a card, an
/// earlier request's card still waiting on a person.
pub(super) const fn access_answer(
    created: bool,
    requested: &AccessRequested<'_>,
) -> Result<AccessAnswer, Unanswered> {
    match (created, requested.state, requested.gate_id.is_some()) {
        (true, AccessOutcome::Raised, true) => Ok(AccessAnswer::Asked),
        (true, AccessOutcome::Approved, true) => Ok(AccessAnswer::Approved),
        (false, AccessOutcome::Covered, false) => Ok(AccessAnswer::Covered),
        (false, AccessOutcome::Pending, _) => Ok(AccessAnswer::Pending),
        _ => Err(Unanswered::Unreachable),
    }
}

/// A 5xx with a registered web problem carries a specific reason. A transport
/// error, including a lost response, leaves the outcome unknown.
pub(super) fn web_unanswered(failure: &crate::Error) -> Unanswered {
    failure.web_problem_code().map_or_else(
        || unanswered(failure),
        |code| Unanswered::Refused(Some(code)),
    )
}

/// A failed call as a tool reads it. A refusal keeps its registry code,
/// whether an HTTP status or the stream carried it. A stream refusal the
/// daemon called retryable stayed unavailable through every attempt, as a
/// 5xx does, so it and anything else is `agentsfleetd` out of reach.
pub(super) fn unanswered(failure: &crate::Error) -> Unanswered {
    match (failure.refusal_status(), failure.refusal_code()) {
        (Some(_status), code) => Unanswered::Refused(code),
        (None, Some(code)) if !failure.is_retryable() => Unanswered::Refused(Some(code)),
        (None, _) => Unanswered::Unreachable,
    }
}
