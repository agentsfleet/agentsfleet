//! The `agentsfleetd` verbs one run's tools reach, fenced by that run.
//!
//! The supervisor holds the run's id and fencing token; a tool holds
//! neither. A message, a schedule create, an edit and a run-now name their
//! call's item, so `agentsfleetd` lands each once and the client retries a
//! blip. Every other tool call is one attempt, and the model decides whether
//! to try again. The context verbs retry too: a read changes nothing and a
//! save is a compare-and-swap on the version it names.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::access_verb::{AccessOutcome, AccessRequest, AccessRequested};
use af_wire::message_verb::MessagePosted;
use af_wire::steer_verb::FleetSteerAccepted;
use afr_tools::FleetsCall;
use afr_tools::verbs::{AccessAnswer, TriggerCall};
use afr_tools::{ScheduleCall, Unanswered};

use crate::client::ControlPlane;

mod decision;
pub(crate) use decision::PendingDecisions;

/// The verbs of one held run, over the control plane, each call carrying
/// the run's fence: [`afr_tools::RunVerbs`] as the supervisor serves it.
#[derive(Debug)]
pub(crate) struct FencedVerbs<'a> {
    plane: &'a ControlPlane,
    run_id: &'a Uuid7,
    fencing_token: u64,
    halt: &'a crate::halt::Halt,
    stop: &'a tokio_util::sync::CancellationToken,
    decisions: &'a PendingDecisions,
}

impl<'a> FencedVerbs<'a> {
    /// The verbs of `run_id`, fenced by `fencing_token`, through `plane`.
    pub(crate) const fn new(
        plane: &'a ControlPlane,
        run_id: &'a Uuid7,
        fencing_token: u64,
        halt: &'a crate::halt::Halt,
        stop: &'a tokio_util::sync::CancellationToken,
        decisions: &'a PendingDecisions,
    ) -> Self {
        Self {
            plane,
            run_id,
            fencing_token,
            halt,
            stop,
            decisions,
        }
    }
}

#[async_trait::async_trait]
impl afr_tools::RunVerbs for FencedVerbs<'_> {
    fn web_timeout(&self) -> std::time::Duration {
        self.plane.tuning.call_timeout
    }

    async fn web_search(
        &self,
        call_number: u64,
        query: &str,
    ) -> Result<af_wire::web::SearchResponse, Unanswered> {
        self.plane
            .web_search(self.run_id, self.fencing_token, call_number, query)
            .await
            .map_err(|failure| web_unanswered(&failure))
    }

    async fn web_extract(
        &self,
        call_number: u64,
        url: &str,
    ) -> Result<af_wire::web::ExtractResponse, afr_tools::WebUnanswered> {
        self.plane
            .web_extract(self.run_id, self.fencing_token, call_number, url)
            .await
            .map_err(|failure| {
                if failure.local_read_permitted() {
                    afr_tools::WebUnanswered::LocalReadPermitted
                } else {
                    afr_tools::WebUnanswered::Unanswered(web_unanswered(&failure))
                }
            })
    }

    async fn durable_task_decision(
        &self,
        input: af_wire::durable_task::DecisionReservationInput,
    ) -> Result<afr_tools::verbs::DecisionEvaluation, Unanswered> {
        self.evaluate(input)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn fleets(&self, call: FleetsCall<'_>) -> Result<String, Unanswered> {
        self.plane
            .fleets(self.run_id, self.fencing_token, call)
            .await
            .map(|body| body.text())
            .map_err(|failure| unanswered(&failure))
    }

    async fn fleet_steer(
        &self,
        fleet: &Uuid7,
        text: &str,
    ) -> Result<FleetSteerAccepted<'static>, Unanswered> {
        let body = self
            .plane
            .fleet_steer(self.run_id, self.fencing_token, fleet, text)
            .await
            .map_err(|failure| unanswered(&failure))?;
        body.decode::<FleetSteerAccepted<'_>>()
            .map(|accepted| FleetSteerAccepted {
                turn_id: Cow::Owned(accepted.turn_id.into_owned()),
                replayed: accepted.replayed,
            })
            .map_err(|failure| unanswered(&failure))
    }

    async fn schedules(&self, call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        self.plane
            .schedules(self.run_id, self.fencing_token, call)
            .await
            .map(|body| body.text())
            .map_err(|failure| unanswered(&failure))
    }

    async fn triggers(&self, call: TriggerCall<'_>) -> Result<String, Unanswered> {
        self.plane
            .triggers(self.run_id, self.fencing_token, call)
            .await
            .map(|body| body.text())
            .map_err(|failure| unanswered(&failure))
    }

    async fn access(&self, request: AccessRequest<'_>) -> Result<AccessAnswer, Unanswered> {
        let body = self
            .plane
            .access(self.run_id, self.fencing_token, request)
            .await
            .map_err(|failure| unanswered(&failure))?;
        let requested = body
            .decode::<AccessRequested<'_>>()
            .map_err(|failure| unanswered(&failure))?;
        access_answer(body.created(), &requested)
    }

    async fn message(&self, call_number: u64, text: &str) -> Result<bool, Unanswered> {
        let body = self
            .plane
            .message(self.run_id, self.fencing_token, call_number, text)
            .await
            .map_err(|failure| unanswered(&failure))?;
        body.decode::<MessagePosted>()
            .map(|posted| posted.delivered)
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_inputs(
        &self,
        mut query: af_wire::durable_task::DurableTaskInputsQuery,
    ) -> Result<af_wire::durable_task::DurableTaskInputsResponse<'static>, Unanswered> {
        query.fencing_token = self.fencing_token;
        self.plane
            .durable_task_inputs(self.run_id, &query)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_bindings(
        &self,
        mut input: af_wire::durable_task::DurableTaskBindingsInput,
    ) -> Result<af_wire::durable_task::DurableTaskBindingsResponse<'static>, Unanswered> {
        input.fencing_token = self.fencing_token;
        self.plane
            .durable_task_bindings(self.run_id, &input)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_input_receipt(
        &self,
        mut input: af_wire::durable_task::DurableTaskInputReceiptInput,
    ) -> Result<af_wire::durable_task::DurableTaskInputReceiptResult, Unanswered> {
        input.fencing_token = self.fencing_token;
        self.plane
            .durable_task_input_receipt(self.run_id, &input)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_publish(
        &self,
        mut input: af_wire::durable_task::DurableTaskEffectInput,
    ) -> Result<af_wire::durable_task::DurableTaskEffect, Unanswered> {
        input.fencing_token = self.fencing_token;
        self.plane
            .durable_task_publish(self.run_id, &input)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_effect(
        &self,
        effect_id: &str,
    ) -> Result<af_wire::durable_task::DurableTaskEffect, Unanswered> {
        let id = Uuid7::parse(effect_id).map_err(|source| {
            let failure = crate::error::Error::from(source);
            tracing::debug!(event = "task_effect_identity_refused", error_code = %failure.code());
            Unanswered::Refused(Some(failure.code()))
        })?;
        self.plane
            .durable_task_effect(self.run_id, &id, self.fencing_token)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn durable_task_effects(
        &self,
        mut query: af_wire::durable_task::DurableTaskEffectsQuery,
    ) -> Result<af_wire::durable_task::DurableTaskEffectsPage, Unanswered> {
        query.fencing_token = self.fencing_token;
        self.plane
            .durable_task_effects(self.run_id, &query)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    async fn context_load(&self) -> Result<af_wire::context::ContextLoadResponse, Unanswered> {
        self.plane
            .context_load(self.run_id, self.fencing_token)
            .await
            .map_err(|failure| unanswered(&failure))
    }

    /// The run's own fence rides every save, whatever the loop named.
    async fn context_save(
        &self,
        request: af_wire::context::ContextSaveRequest,
    ) -> Result<af_wire::context::ContextSaveResponse, Unanswered> {
        let request = af_wire::context::ContextSaveRequest {
            fencing_token: self.fencing_token,
            ..request
        };
        self.plane
            .context_save(self.run_id, &request)
            .await
            .map_err(|failure| unanswered(&failure))
    }
}

/// What an access request did: a 201 raised a card for this run's turn; a
/// 200 found the fleet's approved grant covering it, or, naming a card, an
/// earlier request's card still waiting on a person.
const fn access_answer(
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
fn web_unanswered(failure: &crate::Error) -> Unanswered {
    failure.web_problem_code().map_or_else(
        || unanswered(failure),
        |code| Unanswered::Refused(Some(code)),
    )
}

/// A failed call as a tool reads it. A refusal keeps its registry code,
/// whether an HTTP status or the stream carried it. A stream refusal the
/// daemon called retryable stayed unavailable through every attempt, as a
/// 5xx does, so it and anything else is `agentsfleetd` out of reach.
fn unanswered(failure: &crate::Error) -> Unanswered {
    match (failure.refusal_status(), failure.refusal_code()) {
        (Some(_status), code) => Unanswered::Refused(code),
        (None, Some(code)) if !failure.is_retryable() => Unanswered::Refused(Some(code)),
        (None, _) => Unanswered::Unreachable,
    }
}

#[cfg(test)]
mod tests;

#[async_trait::async_trait]
impl afr_agent::Inbox for FencedVerbs<'_> {
    async fn assign(&self, after_sequence: i64) -> Vec<afr_agent::Folded> {
        // The loop drops this future when the run stops, so a stopped run's
        // last assignment leaves this record alone.
        let event = EVENT_FOLD_ASSIGNMENT_STARTED;
        tracing::debug!(after_sequence, event);
        let assigned: crate::Result<Vec<afr_agent::Folded>> = self
            .plane
            .folds(self.run_id, self.fencing_token, after_sequence)
            .await
            .and_then(|body| {
                body.decode::<af_wire::fold::FoldResponse<'_>>()
                    .map(|reply| {
                        reply
                            .inputs
                            .into_iter()
                            .map(|input| afr_agent::Folded {
                                turn_id: input.turn_id.into_owned(),
                                sequence: input.sequence,
                                text: input.text.into_owned(),
                            })
                            .collect()
                    })
            });
        match assigned {
            Ok(folded) => {
                let (count, event) = (folded.len(), EVENT_FOLD_ASSIGNMENT_COMPLETED);
                tracing::debug!(after_sequence, assigned = count, event);
                folded
            }
            Err(failure) => {
                // The next assignment asks from the same place, so nothing is lost.
                let error_code = failure.code().as_str();
                tracing::warn!(
                    event = EVENT_FOLD_ASSIGNMENT_FAILED,
                    error_code,
                    after_sequence
                );
                Vec::new()
            }
        }
    }
}

/// An assignment of the messages the fleet received while the run works was asked for.
const EVENT_FOLD_ASSIGNMENT_STARTED: &str = "fold_assignment_started";
/// An assignment was answered, with however many messages.
const EVENT_FOLD_ASSIGNMENT_COMPLETED: &str = "fold_assignment_completed";
/// An assignment went unanswered.
const EVENT_FOLD_ASSIGNMENT_FAILED: &str = "fold_assignment_failed";
