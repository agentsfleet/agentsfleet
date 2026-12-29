//! Immutable input and effect receipts are reconciled before root actions resume.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::super::super::recovery_boundary_tests::{Sink, recoverable};
use super::*;

#[derive(Debug)]
pub(super) struct Receipts {
    pub(super) goals: Goals,
    pub(super) inputs: Vec<DurableTaskAcceptedInput>,
    pub(super) recorded: Mutex<Vec<DurableTaskInputReceiptInput>>,
    pub(super) effects: Vec<DurableTaskEffect>,
    pub(super) resolved: Option<DurableTaskEffect>,
    pub(super) reads: Mutex<Vec<String>>,
    pub(super) wrong_receipt: bool,
    /// Every effects page names a later one, past the walk's page bound.
    pub(super) endless: bool,
    /// The first read of the task's inputs that finds `inputs`, counted from 0.
    pub(super) inputs_from: usize,
    /// Where the task's pull request is from the second read of its inputs.
    pub(super) moved_after_first_read: Option<DurableTaskTarget>,
    pub(super) input_reads: AtomicUsize,
    /// The first read of the task's inputs that never answers, counted from 0.
    pub(super) hangs_from: Option<usize>,
    /// The first read of the task's inputs that is refused, counted from 0.
    pub(super) refused_from: Option<usize>,
    /// When the run must end, as every read during it says; a read says what
    /// the start said otherwise.
    pub(super) ends_at: Option<jiff::Timestamp>,
    /// The human message the run was assigned with, as the daemon sends it.
    pub(super) task_source: Option<af_wire::run::TaskSource>,
    /// What answers the saves of a run whose identities a save can carry.
    pub(super) sink: Option<Sink>,
}

#[async_trait::async_trait]
impl RunVerbs for Receipts {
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
        assert!(query.starting_after.is_none());
        let mut input = self.goals.inputs.clone();
        input.execution_deadline = self.ends_at.or(input.execution_deadline);
        let earlier_reads = self.input_reads.fetch_add(1, Ordering::SeqCst);
        let sent = if earlier_reads < self.inputs_from {
            &[]
        } else {
            self.inputs.as_slice()
        };
        input.accepted_inputs = sent
            .iter()
            .filter(|item| item.sequence > query.after_input_sequence.unwrap_or(0))
            .take(1)
            .cloned()
            .collect();
        let applied = self
            .recorded
            .lock()
            .expect("fixture mutex is unpoisoned")
            .iter()
            .filter(|receipt| receipt.mode == DurableTaskInputMode::ApplyHere)
            .count();
        let covered = u64::try_from(applied).expect("a receipt count fits a u64");
        self.answers(earlier_reads).await?;
        let reread = earlier_reads > 0;
        if let Some(task) = input.current_durable_task.as_mut() {
            if let Some(moved) = self.moved_after_first_read.as_ref().filter(|_| reread) {
                task.target = moved.clone();
            }
            task.input_sequence = sent.last().map_or(0, |item| item.sequence);
            task.covered_input_sequence = self
                .inputs
                .iter()
                .filter(|item| item.applied)
                .map(|item| item.sequence)
                .max()
                .unwrap_or(covered)
                .max(covered);
            task.effect_cursor = self.effects.last().map_or(0, |effect| effect.ordinal);
            task.confirmed_effect_watermark = self
                .resolved
                .as_ref()
                .filter(|effect| effect.state == DurableTaskEffectState::Confirmed)
                .map_or_else(
                    || {
                        self.effects
                            .iter()
                            .filter_map(|effect| {
                                (effect.state == DurableTaskEffectState::Confirmed)
                                    .then_some(effect.ordinal)
                            })
                            .max()
                            .unwrap_or(0)
                    },
                    |effect| effect.ordinal,
                );
        }
        Ok(input)
    }
    async fn durable_task_input_receipt(
        &self,
        input: DurableTaskInputReceiptInput,
    ) -> Result<DurableTaskInputReceiptResult, Unanswered> {
        let sequence = self
            .inputs
            .iter()
            .find(|item| item.item_id == input.item_id)
            .map(|item| item.sequence);
        let result = DurableTaskInputReceiptResult {
            item_id: if self.wrong_receipt {
                SOURCE.to_owned()
            } else {
                input.item_id.clone()
            },
            mode: input.mode,
            covered_input_sequence: sequence,
            replayed: false,
        };
        self.recorded
            .lock()
            .expect("fixture mutex is unpoisoned")
            .push(input);
        Ok(result)
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        Ok(DurableTaskEffectsPage {
            effects: self
                .effects
                .iter()
                .filter(|effect| effect.ordinal > query.ordinal_after)
                .cloned()
                .collect(),
            next_cursor: self.endless.then(|| "a later effects page".to_owned()),
        })
    }
    async fn durable_task_effect(&self, effect_id: &str) -> Result<DurableTaskEffect, Unanswered> {
        self.reads
            .lock()
            .expect("fixture mutex is unpoisoned")
            .push(effect_id.to_owned());
        self.resolved.clone().ok_or(Unanswered::Unreachable)
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.goals.durable_task_decision(input).await
    }
}

impl Receipts {
    /// Never comes back for a read that hangs, and refuses one that is refused.
    async fn answers(&self, earlier_reads: usize) -> Result<(), Unanswered> {
        if self.hangs_from.is_some_and(|first| earlier_reads >= first) {
            return std::future::pending().await;
        }
        if self
            .refused_from
            .is_some_and(|first| earlier_reads >= first)
        {
            return Err(Unanswered::Unreachable);
        }
        Ok(())
    }

    /// The run assigned with this task, offered `tools`; `answer` is what a
    /// person answered its question with.
    fn assigned(&self, tools: &[&str], answer: Option<&str>) -> af_wire::run::RunPayload<'static> {
        let mut this_run = assigned_run(tools, 16_384);
        this_run.task_source.clone_from(&self.task_source);
        if self.sink.is_some() {
            let named = recoverable();
            this_run.event.workspace_id = named.event.workspace_id;
            this_run.event.fleet_id = named.event.fleet_id;
            this_run.event.turn_id = named.event.turn_id;
            this_run.run_id = named.run_id;
        }
        if let Some(answer) = answer {
            this_run.event.event_type = af_wire::turn::TurnKind::Continuation;
            this_run.event.request_json = serde_json::json!({
                "message": answer,
                "asked_turn_id": SOURCE,
            })
            .to_string()
            .into();
        }
        this_run
    }
}

pub(super) fn receipts() -> Receipts {
    Receipts {
        goals: goals([evaluation("WAIT", Some(1.0), 0.0)]),
        inputs: vec![],
        recorded: Mutex::new(vec![]),
        effects: vec![],
        resolved: None,
        reads: Mutex::new(vec![]),
        wrong_receipt: false,
        endless: false,
        inputs_from: 0,
        moved_after_first_read: None,
        input_reads: AtomicUsize::new(0),
        hangs_from: None,
        refused_from: None,
        ends_at: None,
        task_source: None,
        sink: None,
    }
}

pub(super) fn accepted(item_id: &str, sequence: u64) -> DurableTaskAcceptedInput {
    DurableTaskAcceptedInput {
        source_turn_id: PENDING.to_owned(),
        item_id: item_id.to_owned(),
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: SOURCE.to_owned(),
            generation: 1,
        },
        sequence,
        action: DurableTaskInputAction::Steer,
        accepted_text: "Preserve the existing tests".to_owned(),
        interpretation: "Do not remove tests when repairing".to_owned(),
        applied: false,
        response_text: None,
    }
}

pub(super) async fn execute(
    script: &Script,
    native: &Receipts,
    recovered: Option<&crate::DurableTaskRecovery>,
) -> crate::Result<crate::RunOutput> {
    execute_with_tools(script, native, recovered, &[], None).await
}

pub(super) async fn execute_with_tools(
    script: &Script,
    native: &Receipts,
    recovered: Option<&crate::DurableTaskRecovery>,
    tools: &[&str],
    answer: Option<&str>,
) -> crate::Result<crate::RunOutput> {
    let never = tokio_util::sync::CancellationToken::new();
    execute_until(&never, vec![], script, native, (recovered, tools, answer)).await
}

/// The same run, its agent also holding `canned`, ended when `stop` is.
pub(super) async fn execute_until(
    stop: &tokio_util::sync::CancellationToken,
    canned: Vec<Box<afr_tools::CatalogTool>>,
    script: &Script,
    native: &Receipts,
    (recovered, tools, answer): (Option<&crate::DurableTaskRecovery>, &[&str], Option<&str>),
) -> crate::Result<crate::RunOutput> {
    let engine = super::super::super::tests::engine(canned, script);
    let this_run = native.assigned(tools, answer);
    let prepared = PreparedDurableTask {
        execution_deadline: native.goals.inputs.execution_deadline,
        inputs: native.goals.inputs.clone(),
    };
    engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: native
                .sink
                .as_ref()
                .map(|sink| sink as &dyn crate::RecoveryBoundarySink),
            run: &this_run,
            prepared_durable_task: Some(&prepared),
            recovered_durable_task: recovered,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: native,
            checkpoint: &crate::testing::Discard,
            inbox: &crate::testing::NoInbox,
            events: &|_| {},
            meter: &Meter::default(),
            stop,
        })
        .await
}
