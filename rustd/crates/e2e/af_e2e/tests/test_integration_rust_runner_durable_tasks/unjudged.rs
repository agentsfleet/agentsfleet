//! The loop a task run uses on a booted lane, answering goal checks locally
//! through the daemon's real reserve/record endpoints without public egress.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_wire::context::{ContextLoadResponse, ContextSaveRequest, ContextSaveResponse};
use af_wire::decision::{
    DecisionAnswer, DecisionOutcome, DecisionQuestion, DecisionRequest, DecisionResult,
    DecisionUsage,
};
use af_wire::durable_task::{
    DecisionCallState, DecisionReceipt, DecisionReceiptInput, DecisionReceiptResult,
    DecisionRecorded, DecisionReservationInput, DecisionReservationResult,
    DurableTaskBindingsInput, DurableTaskBindingsResponse, DurableTaskControlAction,
    DurableTaskControlResponse, DurableTaskEffect, DurableTaskEffectInput, DurableTaskEffectsPage,
    DurableTaskEffectsQuery, DurableTaskInputReceiptInput, DurableTaskInputReceiptResult,
    DurableTaskInputsQuery, DurableTaskInputsResponse,
};
use af_wire::policy::ExecutionPolicy;
use afr_agent::{AgentEngine, AgentRun, Needs, RunOutput};
use afr_tools::RunVerbs;
use afr_tools::verbs::{DecisionEvaluation, ScheduleCall, Unanswered};

use super::wait::DEADLINE;
use crate::fake_model::FakeModel;

/// The real loop for a task run, answering goal checks as `WAIT` through the
/// daemon's native reserve and record HTTP routes.
///
/// A booted lane cannot dial the decision profile's public endpoint through
/// the runner's guarded egress (`af_providers::decision::client`). Wrapping
/// only `RunVerbs::durable_task_decision` keeps the real loop, goal check,
/// native decision accounting, publication, checkpoint and restore intact
/// while substituting a deterministic `WAIT` provider receipt.
#[derive(Debug)]
pub(super) struct WaitingJudge {
    inner: afr_agent::Loop,
    base: String,
    token: String,
}

impl WaitingJudge {
    /// The hosted catalog's loop over `model`, recording `WAIT` goal checks on `base`.
    pub(super) fn over(model: FakeModel, base: String, token: String) -> Self {
        let network = af_egress::Network::new().expect("the runner's egress client builds");
        Self {
            inner: afr_agent::Loop::new(afr_tools::Catalog::hosted(Arc::new(network)), model),
            base,
            token,
        }
    }
}

#[async_trait::async_trait]
impl AgentEngine for WaitingJudge {
    async fn prepare_durable_task(
        &self,
        run: &af_wire::run::RunPayload<'_>,
        verbs: &dyn RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        self.inner.prepare_durable_task(run, verbs).await
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.inner.admit(policy)
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let verbs = WaitingVerbs {
            inner: run.verbs,
            base: &self.base,
            token: &self.token,
            run_id: &run.run.run_id,
            fencing_token: run.run.fencing_token,
        };
        self.inner
            .run(AgentRun {
                workspace: afr_agent::PreparedWorkspace::default(),
                verbs: &verbs,
                ..run
            })
            .await
    }
}

#[derive(Debug)]
struct WaitingVerbs<'a> {
    inner: &'a dyn RunVerbs,
    base: &'a str,
    token: &'a str,
    run_id: &'a str,
    fencing_token: u64,
}

impl WaitingVerbs<'_> {
    async fn reserve_and_record(
        &self,
        mut input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        input.fencing_token = self.fencing_token;
        let client = afd_identity::direct(DEADLINE)
            .build()
            .expect("a bounded decision client");
        let reserve_url = format!(
            "{}/v1/runners/me/runs/{}/durable_tasks/decisions",
            self.base, self.run_id
        );
        let reserve = client
            .post(&reserve_url)
            .bearer_auth(self.token)
            .json(&input)
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(event = "kvm_decision_reserve_failed", %err);
                Unanswered::Unreachable
            })?;
        if !reserve.status().is_success() {
            tracing::warn!(
                event = "kvm_decision_reserve_refused",
                status = reserve.status().as_u16()
            );
            return Err(Unanswered::Refused(None));
        }
        let bytes = reserve.bytes().await.map_err(|err| {
            tracing::warn!(event = "kvm_decision_reserve_body_failed", %err);
            Unanswered::Unreachable
        })?;
        let reserved: DecisionReservationResult<'_> =
            serde_json::from_slice(&bytes).map_err(|err| {
                tracing::warn!(event = "kvm_decision_reserve_decode_failed", %err);
                Unanswered::Refused(None)
            })?;
        match reserved {
            DecisionReservationResult::Existing {
                call_id,
                state,
                recorded,
            } => Ok(DecisionEvaluation {
                call_id,
                state,
                recorded,
                failure: None,
            }),
            DecisionReservationResult::Dispatch { call_id, dispatch } => {
                self.record_wait(&client, call_id, dispatch.request).await
            }
        }
    }

    async fn record_wait(
        &self,
        client: &reqwest::Client,
        call_id: String,
        request: DecisionRequest,
    ) -> Result<DecisionEvaluation, Unanswered> {
        let result = waiting_result(&request);
        let receipt = DecisionReceiptInput {
            fencing_token: self.fencing_token,
            receipt: DecisionReceipt::Provider {
                result: result.clone(),
            },
        };
        let record_url = format!(
            "{}/v1/runners/me/runs/{}/durable_tasks/decisions/{}",
            self.base, self.run_id, call_id
        );
        let response = client
            .patch(&record_url)
            .bearer_auth(self.token)
            .json(&receipt)
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(event = "kvm_decision_record_failed", %err);
                Unanswered::Unreachable
            })?;
        if !response.status().is_success() {
            tracing::warn!(
                event = "kvm_decision_record_refused",
                status = response.status().as_u16()
            );
            return Err(Unanswered::Refused(None));
        }
        let recorded: DecisionReceiptResult = response.json().await.map_err(|err| {
            tracing::warn!(event = "kvm_decision_record_decode_failed", %err);
            Unanswered::Refused(None)
        })?;
        Ok(DecisionEvaluation {
            call_id,
            state: recorded.state,
            recorded: (recorded.state == DecisionCallState::Known).then(|| {
                Box::new(DecisionRecorded {
                    request,
                    result,
                    disposition: recorded.disposition,
                })
            }),
            failure: None,
        })
    }
}

#[async_trait::async_trait]
impl RunVerbs for WaitingVerbs<'_> {
    async fn schedules(&self, call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        self.inner.schedules(call).await
    }

    async fn message(
        &self,
        call_number: u64,
        text: &str,
        channel: Option<&str>,
    ) -> Result<bool, Unanswered> {
        self.inner.message(call_number, text, channel).await
    }

    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        self.inner.durable_task_inputs(query).await
    }

    async fn durable_task_bindings(
        &self,
        input: DurableTaskBindingsInput,
    ) -> Result<DurableTaskBindingsResponse<'static>, Unanswered> {
        self.inner.durable_task_bindings(input).await
    }

    async fn durable_task_control(
        &self,
        durable_task_id: &str,
        action: DurableTaskControlAction,
    ) -> Result<DurableTaskControlResponse, Unanswered> {
        self.inner
            .durable_task_control(durable_task_id, action)
            .await
    }

    async fn durable_task_input_receipt(
        &self,
        input: DurableTaskInputReceiptInput,
    ) -> Result<DurableTaskInputReceiptResult, Unanswered> {
        self.inner.durable_task_input_receipt(input).await
    }

    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.reserve_and_record(input).await
    }

    async fn durable_task_publish(
        &self,
        input: DurableTaskEffectInput,
    ) -> Result<DurableTaskEffect, Unanswered> {
        self.inner.durable_task_publish(input).await
    }

    async fn durable_task_effect(&self, effect_id: &str) -> Result<DurableTaskEffect, Unanswered> {
        self.inner.durable_task_effect(effect_id).await
    }

    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        self.inner.durable_task_effects(query).await
    }

    async fn context_load(&self) -> Result<ContextLoadResponse, Unanswered> {
        self.inner.context_load().await
    }

    async fn context_save(
        &self,
        request: ContextSaveRequest,
    ) -> Result<ContextSaveResponse, Unanswered> {
        self.inner.context_save(request).await
    }
}

fn waiting_result(request: &DecisionRequest) -> DecisionResult {
    let answers = request
        .questions
        .iter()
        .map(|named| (named.name.clone(), waiting_answer(&named.question)))
        .collect();
    DecisionResult {
        reported_model: Some("evaluated-fixture-model".to_owned()),
        usage: Some(DecisionUsage {
            input_tokens: 1000,
            cached_input_tokens: 200,
            cache_write_tokens: 0,
            output_tokens: 100,
        }),
        result: DecisionOutcome::Answered { answers },
    }
}

fn waiting_answer(question: &DecisionQuestion) -> DecisionAnswer {
    match question {
        DecisionQuestion::Noul { .. } => DecisionAnswer::Noul { noul: 0.0 },
        DecisionQuestion::Choice { options, .. } => {
            let selected = options
                .iter()
                .find(|option| option.value == "WAIT")
                .or_else(|| options.first())
                .map_or_default(|option| option.value.clone());
            let probabilities = options
                .iter()
                .map(|option| {
                    let probability = if option.value == selected { 1.0 } else { 0.0 };
                    (option.value.clone(), probability)
                })
                .collect();
            DecisionAnswer::Choice {
                choice: selected,
                confidence: Some(1.0),
                probabilities,
            }
        }
        DecisionQuestion::Score { levels, .. } => DecisionAnswer::Score {
            score: 0.0,
            confidence: Some(1.0),
            probabilities: (0_u32..)
                .zip(levels)
                .map(|(level, _)| (level, if level == 0 { 1.0 } else { 0.0 }))
                .collect(),
        },
    }
}
