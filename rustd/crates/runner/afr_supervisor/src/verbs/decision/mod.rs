//! A fresh native dispatch permits one provider call; receipts precede usable answers.

mod pending;
pub(crate) use pending::PendingDecisions;

use super::FencedVerbs;
use crate::{Result, error};
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use af_providers::decision::{DecisionClient, DecisionEvaluator as _, DecisionTimeouts};
use af_wire::durable_task::{
    DecisionCallState, DecisionDispatch, DecisionNotSentCause, DecisionReceipt, DecisionRecorded,
    DecisionReservationInput, DecisionReservationResult, DecisionRetryDelay,
    DecisionUnavailableCause,
};
use afr_tools::verbs::DecisionEvaluation;

impl FencedVerbs<'_> {
    fn max_decision_attempts(&self) -> usize {
        self.plane
            .tuning
            .decision_max_attempts
            .clamp(1, crate::config::DECISION_MAX_ATTEMPTS)
    }

    pub(super) async fn evaluate(
        &self,
        mut input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation> {
        input.fencing_token = self.fencing_token;
        let max_attempts = self.max_decision_attempts();
        let may_retry = input.retry_of.is_none();
        for attempt in 0..max_attempts {
            let body = self
                .plane
                .durable_task_decision_reserve(self.run_id, &input)
                .await?;
            let (evaluated, retry) = match body.decode::<DecisionReservationResult<'_>>()? {
                DecisionReservationResult::Existing {
                    call_id,
                    state,
                    recorded,
                } => {
                    return Ok(DecisionEvaluation {
                        call_id,
                        state,
                        recorded,
                    });
                }
                DecisionReservationResult::Dispatch { call_id, dispatch } => {
                    self.dispatch(call_id, *dispatch).await?
                }
            };
            let Some((delay, expires_at)) =
                retry.filter(|_| attempt + 1 < max_attempts && may_retry)
            else {
                return Ok(evaluated);
            };
            if expires_at <= af_core::clock::now()
                || delay >= af_core::clock::elapsed(af_core::clock::now(), expires_at)
            {
                return Ok(evaluated);
            }
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return Ok(evaluated),
                () = tokio::time::sleep(delay) => {},
            }
            if expires_at <= af_core::clock::now() {
                return Ok(evaluated);
            }
            input.retry_of = Some(evaluated.call_id);
            input.operation_id = af_crypto::entropy::Entropy::new()
                .uuid7(af_core::clock::now())?
                .to_string();
        }
        Err(error::config("decision retry bound exceeded"))
    }

    async fn durable_task_activity(&self, frame: af_wire::activity::ActivityFrame<'static>) {
        let request = af_wire::activity::ActivityRequest {
            frames: vec![frame],
        };
        // Progress cannot lengthen the decision's physical/logical deadline.
        let _sent = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            self.plane.activity(self.run_id, &request),
        )
        .await;
    }

    async fn dispatch(
        &self,
        call_id: String,
        dispatch: DecisionDispatch<'_>,
    ) -> Result<(
        DecisionEvaluation,
        Option<(std::time::Duration, jiff::Timestamp)>,
    )> {
        let call = Uuid7::parse(&call_id)?;
        if dispatch.request.call_id != call_id {
            return Err(error::config(
                "native decision dispatch names another physical call",
            ));
        }
        // PostgreSQL marks this call issued before returning Dispatch. Repeating
        // the reservation returns Existing, never permission for another physical call.
        let request = dispatch.request.clone();
        let mut progress = progress_of(&call_id, &dispatch);
        self.durable_task_activity(
            af_wire::activity::ActivityFrame::DurableTaskDecisionStarted(progress.clone()),
        )
        .await;
        let expires_at = dispatch.expires_at;
        let attempt = dispatch.attempt;
        let receipt = physical(dispatch, self.plane.tuning.decision, self.stop).await;
        let retry = retry_delay(&receipt, self.plane.tuning.decision_retry_backoff)
            .filter(|_| usize::from(attempt) + 1 < self.max_decision_attempts())
            .map(|delay| (delay, expires_at));
        let recorded = match &receipt {
            DecisionReceipt::Provider { result } => Some(result.clone()),
            DecisionReceipt::Unknown { .. } | DecisionReceipt::NotSent { .. } => None,
        };
        let result = self.record_receipt(&call, receipt).await?;
        progress.phase = if result.state == DecisionCallState::Known {
            af_wire::activity::DurableTaskActivityPhase::Recorded
        } else {
            af_wire::activity::DurableTaskActivityPhase::Unavailable
        };
        self.durable_task_activity(
            af_wire::activity::ActivityFrame::DurableTaskDecisionCompleted(progress),
        )
        .await;
        let retry = retry.filter(|_| result.state == DecisionCallState::Unknown);
        Ok((
            DecisionEvaluation {
                call_id,
                state: result.state,
                recorded: recorded
                    .filter(|_| result.state == DecisionCallState::Known)
                    .map(|result_body| {
                        Box::new(DecisionRecorded {
                            request,
                            result: result_body,
                            disposition: result.disposition,
                        })
                    }),
            },
            retry,
        ))
    }

    async fn record_receipt(
        &self,
        call: &Uuid7,
        receipt: DecisionReceipt,
    ) -> Result<af_wire::durable_task::DecisionReceiptResult> {
        let input = garde::Unvalidated::new(af_wire::durable_task::DecisionReceiptInput {
            fencing_token: self.fencing_token,
            receipt,
        })
        .validate()?
        .into_inner();
        let input = self.decisions.retain(call.clone(), input)?;
        self.decisions
            .record(self.plane, self.halt, self.run_id, call, &input)
            .await
    }
}

fn progress_of(
    call_id: &str,
    dispatch: &DecisionDispatch<'_>,
) -> af_wire::activity::DurableTaskActivity {
    let request = &dispatch.request;
    af_wire::activity::DurableTaskActivity {
        activity_id: call_id.to_owned(),
        durable_task_id: request
            .state
            .get("durable_task")
            .and_then(|task| task.get("durable_task_id"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        source_turn_id: request
            .state
            .get("source_turn_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        operation: match request.purpose {
            af_wire::decision::DecisionPurpose::Goal => {
                af_wire::activity::DurableTaskActivityOperation::Goal
            }
        },
        phase: af_wire::activity::DurableTaskActivityPhase::Starting,
        provider: Some(
            match dispatch.assignment.profile.api {
                af_wire::decision::DecisionApi::Typesafe => "typesafe",
                af_wire::decision::DecisionApi::Openai => "openai",
                af_wire::decision::DecisionApi::Perplexity => "perplexity",
                af_wire::decision::DecisionApi::Cloudflare => "cloudflare",
            }
            .to_owned(),
        ),
        model: Some(dispatch.assignment.profile.model.clone()),
        completed: 0,
        total: None,
        bytes: None,
        sequence: None,
    }
}

async fn physical(
    dispatch: DecisionDispatch<'_>,
    timeouts: DecisionTimeouts,
    stop: &tokio_util::sync::CancellationToken,
) -> DecisionReceipt {
    let credential = SecretString::new(dispatch.api_key.into_owned());
    let now = af_core::clock::now();
    if stop.is_cancelled() || dispatch.expires_at <= now {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        };
    }
    let Ok(profile) = garde::Unvalidated::new(dispatch.assignment.profile).validate() else {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        };
    };
    let Ok(request) = garde::Unvalidated::new(dispatch.request).validate() else {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        };
    };
    let Ok(client) = DecisionClient::new(profile, credential, timeouts) else {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Build,
        };
    };
    let now = af_core::clock::now();
    if stop.is_cancelled() || dispatch.expires_at <= now {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        };
    }
    let result = tokio::select! {
        biased;
        () = stop.cancelled() => return DecisionReceipt::Unknown { cause: DecisionUnavailableCause::Transport },
        result = tokio::time::timeout(af_core::clock::elapsed(now, dispatch.expires_at), client.evaluate(&request)) => result,
    };
    match result {
        Ok(Ok(result)) => DecisionReceipt::Provider { result },
        Ok(Err(failure)) if failure.decision_not_sent() => DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        },
        Ok(Err(failure)) => DecisionReceipt::Unknown {
            cause: unavailable(&failure),
        },
        Err(_) => DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::Timeout,
        },
    }
}

fn unavailable(failure: &af_providers::Error) -> DecisionUnavailableCause {
    failure
        .decision_status()
        .map_or(DecisionUnavailableCause::Transport, |status| {
            let retry_delay =
                failure
                    .decision_retry_after()
                    .map_or(DecisionRetryDelay::Unspecified, |delay| {
                        u32::try_from(delay.as_millis())
                            .map_or(DecisionRetryDelay::TooLong, |milliseconds| {
                                DecisionRetryDelay::WithinBudget { milliseconds }
                            })
                    });
            DecisionUnavailableCause::ProviderStatus {
                status,
                retry_delay,
            }
        })
}

fn retry_delay(
    receipt: &DecisionReceipt,
    fallback_backoff: std::time::Duration,
) -> Option<std::time::Duration> {
    let DecisionReceipt::Unknown {
        cause:
            DecisionUnavailableCause::ProviderStatus {
                status: 429 | 529,
                retry_delay,
            },
    } = receipt
    else {
        return None;
    };
    match retry_delay {
        DecisionRetryDelay::Unspecified => Some(fallback_backoff),
        DecisionRetryDelay::WithinBudget { milliseconds } => {
            Some(std::time::Duration::from_millis(u64::from(*milliseconds)))
        }
        DecisionRetryDelay::TooLong => None,
    }
}

#[cfg(test)]
mod tests;
