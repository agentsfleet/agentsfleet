//! Prepare one fleet turn and run it with its memory window and guest agent.

use af_wire::memory::MemoryLoadResponse;
use af_wire::report::FailureClass;
use afr_guest_client::{AgentSlot, Unavailable};
use afr_memory::Seed;

use super::{
    DETAIL_MEMORY, DETAIL_RENEWAL, DETAIL_TURN, EVENT_LOAD_FAILED, Run, park::Worked,
    refusal::failed, segments::Segment,
};
use crate::activity::ActivitySink;
use crate::memory;
use crate::turns::FleetTurns;

impl Run<'_> {
    /// Everything that holds the fleet's turn: setup and the run. The sandbox
    /// the run used comes back with its ending, for the run to park or
    /// destroy once the cut and the report decide.
    ///
    /// The interrupt ends the run early, and the caller's ending replaces
    /// whatever this returns.
    pub(super) async fn work(
        &self,
        turns: &FleetTurns,
        sink: ActivitySink,
        admission: afr_agent::Result<afr_agent::Needs>,
    ) -> Worked {
        let lessee = self.lessee;
        let needs = match admission {
            Ok(needs) => needs,
            Err(refusal) => return self.unhosted(&refusal).into(),
        };
        let turn_key = self
            .payload
            .subagent
            .as_ref()
            .and_then(|ctx| af_core::id::Uuid7::parse(&ctx.lane_id).ok())
            .or_else(|| {
                let task = self.payload.durable_task.as_ref()?;
                af_core::id::Uuid7::parse(&task.durable_task_id).ok()
            })
            .unwrap_or_else(|| self.ids.fleet.clone());
        let assigned = tokio::select! {
            turn = turns.assign(&turn_key) => turn,
            () = self.interrupt.cancelled() => {
                return failed(FailureClass::RenewalTerminate, DETAIL_RENEWAL).into();
            }
        };
        let Some(_turn) = assigned else {
            return failed(FailureClass::StartupPosture, DETAIL_TURN).into();
        };
        let verbs = crate::verbs::FencedVerbs::new(
            &lessee.plane,
            &self.ids.run,
            self.payload.fencing_token,
            &lessee.halt,
            &self.interrupt,
            &self.decisions,
        );
        let prepared = match lessee
            .agent
            .prepare_durable_task(self.payload, &verbs)
            .await
        {
            Ok(prepared) => prepared,
            Err(failure) => {
                return self
                    .fail(
                        &failure,
                        FailureClass::StartupPosture,
                        "task_preparation_failed",
                        "the bound task's inputs could not be read",
                    )
                    .into();
            }
        };
        self.with_memory(needs.sandbox, sink, prepared.as_ref())
            .await
    }

    async fn with_memory(
        &self,
        needs_sandbox: bool,
        sink: ActivitySink,
        prepared: Option<&afr_agent::PreparedDurableTask>,
    ) -> Worked {
        let lessee = self.lessee;
        // The window rides the run from a daemon at this release; only a
        // run without one costs the memory read, and only that read is timed.
        let read;
        let decoded;
        let memory = if let Some(window) = self.payload.memory.as_ref() {
            afr_telemetry::record::memory_source(afr_telemetry::labels::MemorySource::Inline);
            window
        } else {
            afr_telemetry::record::memory_source(afr_telemetry::labels::MemorySource::Fallback);
            let loading = self.timeline.start(Segment::Memory);
            read = match memory::load(&lessee.plane, &self.ids.run).await {
                Ok(read) => read,
                Err(failure) => {
                    return self
                        .refuse(&failure, EVENT_LOAD_FAILED, DETAIL_MEMORY)
                        .into();
                }
            };
            decoded = match read.decode::<MemoryLoadResponse<'_>>() {
                Ok(decoded) => decoded,
                Err(failure) => {
                    return self
                        .refuse(&failure, EVENT_LOAD_FAILED, DETAIL_MEMORY)
                        .into();
                }
            };
            loading.stop();
            &decoded
        };
        let recaller = memory::Recaller::new(&lessee.plane, &self.ids.run, self.payload);
        let seed = Seed {
            window: &memory.memory,
            shared: &memory.shared,
            publish: memory.publish,
            recall: Some(&recaller),
        };
        self.execute(needs_sandbox, seed, sink, prepared).await
    }

    async fn execute(
        &self,
        needs_sandbox: bool,
        seed: Seed<'_>,
        sink: ActivitySink,
        prepared: Option<&afr_agent::PreparedDurableTask>,
    ) -> Worked {
        if needs_sandbox {
            self.sandboxed(seed, sink, prepared).await
        } else {
            self.api_only(seed, sink, prepared).await
        }
    }

    async fn api_only(
        &self,
        seed: Seed<'_>,
        sink: ActivitySink,
        prepared: Option<&afr_agent::PreparedDurableTask>,
    ) -> Worked {
        let none = AgentSlot::unavailable(Unavailable::NoSandbox);
        let recovered = match self.recover_without_sandbox(prepared).await {
            Ok(recovered) => recovered,
            Err(failure) => {
                return self
                    .refuse(
                        &failure,
                        "task_restore_failed",
                        "durable task recovery could not be established",
                    )
                    .into();
            }
        };
        let recovered_turn = match crate::recovery::NativeTurn::new(
            &self.lessee.plane,
            &self.ids.run,
            self.payload.fencing_token,
            &self.lessee.recovery.transfers,
        )
        .restore(
            self.payload,
            af_wire::run::TurnWorkspace::ApiOnly,
            None,
            &self.interrupt,
        )
        .await
        {
            Ok(saved) => saved,
            Err(failure) => {
                return self
                    .refuse(
                        &failure,
                        "turn_restore_failed",
                        "ordinary turn recovery could not be established",
                    )
                    .into();
            }
        };
        let prepared_uploads = self.prepare_api_only_uploads().await;
        let (capture, owner) = super::recovery_boundary::BoundaryOwner::new(
            self,
            super::recovery_boundary::Workspace::ApiOnly,
        );
        owner
            .beside(self.drive(
                (seed, &prepared_uploads),
                (&none, false),
                sink,
                prepared,
                super::drive::Recovered {
                    task: recovered.as_ref(),
                    turn: recovered_turn.as_ref(),
                },
                &capture,
            ))
            .await
            .0
            .into()
    }

    async fn prepare_api_only_uploads(&self) -> Vec<afr_agent::PreparedUpload> {
        if !super::uploads::has_uploads(self.payload) {
            return Vec::new();
        }
        super::uploads::prepare_run_uploads(
            self.ids.run.as_str(),
            &self.lessee.recovery.transfers,
            self.payload,
            None,
        )
        .await
    }
}
