//! Publication runs through the offered root tool and the agent/run boundaries.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::*;
use crate::fixture::Checkout;

#[derive(Debug)]
pub(super) struct Publisher {
    pub(super) goals: Goals,
    pub(super) published: Mutex<Vec<DurableTaskEffectInput>>,
}

impl Publisher {
    pub(super) fn receipt() -> DurableTaskEffect {
        DurableTaskEffect {
            effect_id: ITEM.to_owned(),
            ordinal: 1,
            state: DurableTaskEffectState::Confirmed,
            expected_head: "a".repeat(40),
            tested_tree: "b".repeat(40),
            commit: Some("c".repeat(40)),
            pull_request_url: "https://github.com/example/project/pull/7".to_owned(),
            refusal: None,
        }
    }
}

#[async_trait::async_trait]
impl RunVerbs for Publisher {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        let mut inputs = self.goals.durable_task_inputs(query).await?;
        if !self
            .published
            .lock()
            .expect("fixture mutex is unpoisoned")
            .is_empty()
            && let Some(task) = inputs.current_durable_task.as_mut()
        {
            task.effect_cursor = 1;
            task.confirmed_effect_watermark = 1;
        }
        Ok(inputs)
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        let published = !self
            .published
            .lock()
            .expect("fixture mutex is unpoisoned")
            .is_empty();
        Ok(DurableTaskEffectsPage {
            effects: if published && query.ordinal_after == 0 {
                vec![Self::receipt()]
            } else {
                vec![]
            },
            next_cursor: None,
        })
    }
    async fn durable_task_publish(
        &self,
        input: DurableTaskEffectInput,
    ) -> Result<DurableTaskEffect, Unanswered> {
        self.published
            .lock()
            .expect("fixture mutex is unpoisoned")
            .push(input);
        Ok(Self::receipt())
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.goals.durable_task_decision(input).await
    }
}

pub(super) fn publisher() -> Publisher {
    let mut goals = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    goals
        .inputs
        .current_durable_task
        .as_mut()
        .expect("the goal fixture names a current task")
        .target = DurableTaskTarget::ExistingPr {
        repository: "example/project".to_owned(),
        repository_id: 1,
        number: 7,
        branch: "repair".to_owned(),
        base: "main".to_owned(),
        head: "a".repeat(40),
        tree: "d".repeat(40),
        url: "https://github.com/example/project/pull/7".to_owned(),
    };
    Publisher {
        goals,
        published: Mutex::new(vec![]),
    }
}

/// The pull request's checkout with one repair in it, and a publisher whose
/// task stands at that pull request's tree.
pub(super) async fn repaired() -> (Checkout, Publisher) {
    let checkout = Checkout::start().await;
    checkout.write("src/lib.rs", b"repair\n");
    let native = publisher_of(&checkout);
    (checkout, native)
}

/// A publisher whose task stands at `checkout`'s tree.
pub(super) fn publisher_of(checkout: &Checkout) -> Publisher {
    let mut native = publisher();
    if let Some(task) = native.goals.inputs.current_durable_task.as_mut()
        && let DurableTaskTarget::ExistingPr { tree, .. } = &mut task.target
    {
        tree.clone_from(&checkout.base);
    }
    native
}

pub(super) async fn publish(
    script: &Script,
    native: &Publisher,
    agent: &afr_guest_client::AgentSlot<'_>,
) -> crate::Result<crate::RunOutput> {
    let tool = &afr_tools::catalog::RUN_COMMAND;
    let engine = super::super::super::tests::engine(vec![Canned::boxed(tool, "unused")], script);
    let this_run = assigned_run(&[tool.name()], 16_384);
    let prepared = PreparedDurableTask {
        execution_deadline: native.goals.inputs.execution_deadline,
        inputs: native.goals.inputs.clone(),
    };
    engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            run: &this_run,
            prepared_durable_task: Some(&prepared),
            recovered_durable_task: None,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent,
            mint: &af_egress::testing::CountingMint::never(),
            verbs: native,
            checkpoint: &crate::testing::Discard,
            inbox: &crate::testing::NoInbox,
            events: &|_| {},
            meter: &Meter::default(),
            stop: &tokio_util::sync::CancellationToken::new(),
        })
        .await
}
