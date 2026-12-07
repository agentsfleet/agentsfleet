//! The loop a task run uses on a booted lane, where no goal check answers.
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

use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskContext, DurableTaskDisposition, DurableTaskReport,
};
use af_wire::policy::ExecutionPolicy;
use afr_agent::{AgentEngine, AgentRun, Completed, Failure, Needs, ResultOutcome, RunOutput};

use crate::fake_model::FakeModel;

/// The real loop for a task run, standing in for the goal check after its
/// action group.
///
/// A booted lane cannot answer a goal check: the supervisor's decision client
/// dials the decision profile's public endpoint through the runner's guarded
/// egress (`af_providers::decision::client`). With no decision model the loop
/// stops the run after its first action group (`afr_agent` `loop/durable_task.rs`,
/// `assess_durable_task`) and files no task report. This ends that stopped run
/// as a check that judged the task blocked ends it: answered, carrying a
/// `blocked` report with no decision call. The supervisor sends a task report
/// only with a processed run (`afr_supervisor` `report/mod.rs`, `report`), so a
/// report on the stopped run would never reach the daemon. Its publication,
/// checkpoint and restore stay the loop's and the supervisor's own.
#[derive(Debug)]
pub(super) struct Unjudged(afr_agent::Loop);

impl Unjudged {
    /// The hosted catalog's loop over `model`.
    pub(super) fn over(model: FakeModel) -> Self {
        let network = af_egress::Network::new().expect("the runner's egress client builds");
        Self(afr_agent::Loop::new(
            afr_tools::Catalog::hosted(Arc::new(network)),
            model,
        ))
    }
}

#[async_trait::async_trait]
impl AgentEngine for Unjudged {
    async fn prepare_durable_task(
        &self,
        run: &af_wire::run::RunPayload<'_>,
        verbs: &dyn afr_tools::RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        self.0.prepare_durable_task(run, verbs).await
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.0.admit(policy)
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let mut output = self.0.run(run).await?;
        let stopped = matches!(
            &output.result.outcome,
            ResultOutcome::Failed(Failure { class: None, .. })
        );
        let report = output
            .recovery
            .as_ref()
            .filter(|_| stopped && output.task.is_none())
            .map(|recovery| blocked(&recovery.task));
        if report.is_some() {
            output.task = report;
            output.result.outcome = ResultOutcome::Completed(Completed);
            output.result.content = afr_agent::testing::GOAL_BLOCKED.into();
        }
        Ok(output)
    }
}

/// A blocked report on `task` as its run last read it.
fn blocked(task: &DurableTaskContext<'_>) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.durable_task_id.clone().into_owned(),
            generation: task.generation,
        },
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: task.covered_input_sequence,
        effect_watermark: task.confirmed_effect_watermark,
    }
}
