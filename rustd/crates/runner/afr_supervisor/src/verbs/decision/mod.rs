//! A fresh native dispatch permits one provider call; receipts precede usable answers.

mod pending;
mod retry;
pub(crate) use pending::PendingDecisions;

use self::retry::{retry_delay, unavailable, waits};
use super::FencedVerbs;
use crate::{Result, error};
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use af_providers::decision::{DecisionClient, DecisionEvaluator as _, DecisionTimeouts};
use af_wire::durable_task::{
    DecisionCallState, DecisionDispatch, DecisionNotSentCause, DecisionReceipt, DecisionRecorded,
    DecisionReservationInput, DecisionReservationResult, DecisionUnavailableCause,
};
use afr_tools::verbs::DecisionEvaluation;

type Dispatched = (
    DecisionEvaluation,
    Option<(std::time::Duration, jiff::Timestamp)>,
);

impl FencedVerbs<'_> {
    pub(super) async fn evaluate(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation> {
        let http = &self.plane.decision_http;
        self.evaluate_with(input, async move |dispatch, timeouts, stop| {
            physical(http, dispatch, timeouts, &stop).await
        })
        .await
    }

    async fn evaluate_with<F, Fut>(
        &self,
        mut input: DecisionReservationInput,
        mut run_physical: F,
    ) -> Result<DecisionEvaluation>
    where
        F: FnMut(
            DecisionDispatch<'static>,
            DecisionTimeouts,
            tokio_util::sync::CancellationToken,
        ) -> Fut,
        Fut: Future<Output = DecisionReceipt>,
    {
        input.fencing_token = self.fencing_token;
        // Only transient transport errors, 408, 429, or 5xx are sent again,
        // and every send keeps the first one's quote, evidence and deadline.
        let mut waits = waits();
        loop {
            let wait = waits.next();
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
                        failure: None,
                    });
                }
                DecisionReservationResult::Dispatch { call_id, dispatch } => {
                    let owned = DecisionDispatch {
                        api_key: std::borrow::Cow::Owned(dispatch.api_key.into_owned()),
                        ..*dispatch
                    };
                    self.dispatch_with(call_id, owned, wait, &mut run_physical)
                        .await?
                }
            };
            let Some((delay, expires_at)) = retry else {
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
    }

    async fn durable_task_activity(&self, frame: af_wire::activity::ActivityFrame<'static>) {
        let request = af_wire::activity::ActivityRequest {
            frames: vec![frame],
        };
        // Progress cannot lengthen the decision's physical/logical deadline.
        let _sent = tokio::time::timeout(
            crate::activity::PROGRESS_SEND_TIMEOUT,
            self.plane.activity(self.run_id, &request),
        )
        .await;
    }

    async fn dispatch_with<F, Fut>(
        &self,
        call_id: String,
        dispatch: DecisionDispatch<'static>,
        wait: Option<std::time::Duration>,
        run_physical: &mut F,
    ) -> Result<Dispatched>
    where
        F: FnMut(
            DecisionDispatch<'static>,
            DecisionTimeouts,
            tokio_util::sync::CancellationToken,
        ) -> Fut,
        Fut: Future<Output = DecisionReceipt>,
    {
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
        let receipt = run_physical(dispatch, self.plane.tuning.decision, self.stop.clone()).await;
        let retry = (!self.stop.is_cancelled())
            .then(|| {
                wait.and_then(|wait| retry_delay(&receipt, wait))
                    .map(|delay| (delay, expires_at))
            })
            .flatten();
        let made = receipt.clone();
        let input = garde::Unvalidated::new(af_wire::durable_task::DecisionReceiptInput {
            fencing_token: self.fencing_token,
            receipt,
        })
        .validate()?
        .into_inner();
        let input = self.decisions.retain(call.clone(), input)?;
        let result = self
            .decisions
            .record(self.plane, self.halt, self.run_id, &call, &input)
            .await?;
        progress.phase = if result.state == DecisionCallState::Known {
            af_wire::activity::DurableTaskActivityPhase::Recorded
        } else {
            af_wire::activity::DurableTaskActivityPhase::Unavailable
        };
        self.durable_task_activity(
            af_wire::activity::ActivityFrame::DurableTaskDecisionCompleted(progress),
        )
        .await;
        Ok(finish_dispatch(call_id, request, made, &result, retry))
    }
}

fn finish_dispatch(
    call_id: String,
    request: af_wire::decision::DecisionRequest,
    made: DecisionReceipt,
    result: &af_wire::durable_task::DecisionReceiptResult,
    retry: Option<(std::time::Duration, jiff::Timestamp)>,
) -> Dispatched {
    let retry = retry.filter(|_| result.state == DecisionCallState::Unknown);
    let (recorded, failure) = match made {
        DecisionReceipt::Provider { result } => (Some(result), None),
        failure => (None, Some(failure)),
    };
    let recorded = recorded
        .filter(|_| result.state == DecisionCallState::Known)
        .map(|result_body| {
            Box::new(DecisionRecorded {
                request,
                result: result_body,
                disposition: result.disposition,
            })
        });
    (
        DecisionEvaluation {
            call_id,
            state: result.state,
            recorded,
            failure,
        },
        retry,
    )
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
            .get("task")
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

fn pooled_http(
    pool: &std::sync::OnceLock<reqwest::Client>,
    connect: std::time::Duration,
) -> Result<reqwest::Client, af_providers::Error> {
    pooled_http_with(pool, || DecisionClient::guarded_http(connect))
}

fn pooled_http_with(
    pool: &std::sync::OnceLock<reqwest::Client>,
    build: impl FnOnce() -> Result<reqwest::Client, af_providers::Error>,
) -> Result<reqwest::Client, af_providers::Error> {
    if let Some(client) = pool.get() {
        return Ok(client.clone());
    }
    let client = build()?;
    let _installed = pool.set(client.clone());
    Ok(pool.get().cloned().unwrap_or(client))
}

async fn physical(
    http_pool: &std::sync::OnceLock<reqwest::Client>,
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
    let Ok(http) = pooled_http(http_pool, timeouts.connect) else {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Build,
        };
    };
    let client =
        DecisionClient::with_client(http, profile, credential).with_physical(timeouts.physical);
    execute_call(client, request, dispatch.expires_at, stop).await
}

async fn execute_call(
    client: DecisionClient,
    request: garde::Valid<af_wire::decision::DecisionRequest>,
    expires_at: jiff::Timestamp,
    stop: &tokio_util::sync::CancellationToken,
) -> DecisionReceipt {
    let now = af_core::clock::now();
    if stop.is_cancelled() || expires_at <= now {
        return DecisionReceipt::NotSent {
            cause: DecisionNotSentCause::Preflight,
        };
    }
    let result = tokio::select! {
        biased;
        () = stop.cancelled() => return DecisionReceipt::Unknown { cause: DecisionUnavailableCause::Transport },
        result = tokio::time::timeout(af_core::clock::elapsed(now, expires_at), client.evaluate(&request)) => result,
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

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "pool_tests.rs"]
mod pool_tests;

#[cfg(test)]
#[path = "evaluate_tests.rs"]
mod evaluate_tests;
