//! Native task files and base custody remain separate from event-owned recovery.
//! Files cross through direct streaming imports and quiesce walks, never a host
//! path into the workspace.
//!
//! Host checkout verifies the target commit OID before vsock import; the base
//! walk catalog is retained so the first task save hashes only edited files.

use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointMode, CheckpointPlan, DurableTaskContext, DurableTaskTarget,
};
use afr_engine::Sandbox;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{
    Run,
    quiesce::{QuiesceSource, release},
    recovery::{DurableTaskState, State, committed, quiesce_task, recovered_history},
};
use crate::{
    Result, error,
    recovery::{
        BuildCachePolicy, Capture, FileSlot, Landing, Lineage, Restore, Taken, tracked_paths,
    },
};

impl Run<'_> {
    pub(super) async fn native_workspace(
        &self,
        task: &DurableTaskContext<'static>,
        sandbox: &dyn Sandbox,
        scope: &Uuid7,
        taken: &Taken,
        slot: Option<&FileSlot<'_>>,
    ) -> Result<State> {
        if let Some(moved_head) = task.moved_head()
            && matches!(task.target, DurableTaskTarget::ExistingPr { .. })
        {
            let mut state = self
                .native_base_state(task, sandbox, scope, taken, slot)
                .await?;
            let restored = Restore {
                plane: &self.lessee.plane,
                transfers: &self.lessee.recovery.transfers,
                run: &self.ids.run,
                workspace: scope,
                fence: self.payload.fencing_token,
                task,
                stop: &self.interrupt,
            }
            .run_history_only()
            .await?;
            state.history = Some(
                recovered_history(task, &restored.plan, &restored.history)
                    .with_moved_head(moved_head.to_owned()),
            );
            return Ok(State::DurableTask(Box::new(state)));
        }
        if task.checkpoint_id.is_some() {
            let landing = Landing {
                sandbox,
                spools: self.lessee.staging.root(),
            };
            let restored = Restore {
                plane: &self.lessee.plane,
                transfers: &self.lessee.recovery.transfers,
                run: &self.ids.run,
                workspace: scope,
                fence: self.payload.fencing_token,
                task,
                stop: &self.interrupt,
            }
            .run(Some(landing))
            .await?;
            return Ok(State::DurableTask(Box::new(DurableTaskState {
                history: Some(recovered_history(task, &restored.plan, &restored.history)),
                base: Some(restored.plan),
                base_paths: restored.base_paths,
                base_walk: None,
                saved: None,
            })));
        }
        if matches!(task.target, DurableTaskTarget::ExistingPr { .. }) {
            return self
                .native_base_state(task, sandbox, scope, taken, slot)
                .await
                .map(|state| State::DurableTask(Box::new(state)));
        }
        Ok(State::DurableTask(Box::default()))
    }

    async fn native_base_state(
        &self,
        task: &DurableTaskContext<'static>,
        sandbox: &dyn Sandbox,
        scope: &Uuid7,
        taken: &Taken,
        slot: Option<&FileSlot<'_>>,
    ) -> Result<DurableTaskState> {
        let quiesced = quiesce_task(sandbox, self.lessee.staging.root(), None).await?;
        let captured = Capture {
            plane: &self.lessee.plane,
            transfers: &self.lessee.recovery.transfers,
            run: &self.ids.run,
            workspace: scope,
            fence: self.payload.fencing_token,
            task,
            taken,
            mode: CheckpointMode::RetainBase,
            base: None,
            stop: &self.interrupt,
            lineage: None,
            slot,
            build_cache: None,
        }
        .run_over(
            Some(&QuiesceSource(&*quiesced)),
            Zeroizing::new(Vec::new()),
            Vec::new(),
        )
        .await;
        let walk_id = captured
            .as_ref()
            .ok()
            .and_then(|(_, lineage)| lineage.as_ref().map(Lineage::head).cloned());
        release(quiesced, walk_id.as_ref()).await;
        let (base, base_walk) = captured?;
        let base_paths = Restore {
            plane: &self.lessee.plane,
            transfers: &self.lessee.recovery.transfers,
            run: &self.ids.run,
            workspace: scope,
            fence: self.payload.fencing_token,
            task,
            stop: &self.interrupt,
        }
        .base_paths(&base)
        .await?;
        let commit_oid = base.base_commit_oid.clone().or_else(|| match &task.target {
            DurableTaskTarget::ExistingPr { head, .. } => Some(head.clone()),
            DurableTaskTarget::ApiOnly => None,
        });
        Ok(DurableTaskState {
            history: None,
            base: Some(base),
            base_paths,
            base_walk: commit_oid.zip(base_walk),
            saved: None,
        })
    }

    /// Runs one incremental durable-task quiesce and capture under `lineage`,
    /// releasing the quiesce before returning.
    #[expect(
        clippy::too_many_arguments,
        reason = "shared capture helper carries the caller's recovery context without a throwaway struct"
    )]
    pub(super) async fn capture_task_quiesce(
        &self,
        sandbox: &dyn Sandbox,
        state: Option<&DurableTaskState>,
        scope: &Uuid7,
        taken: &Taken,
        task: &DurableTaskContext<'_>,
        history: Zeroizing<Vec<u8>>,
        lineage: Option<&Lineage>,
        stop: &CancellationToken,
    ) -> Result<(CheckpointPlan, Option<Lineage>)> {
        let base_paths = state.map_or_else(Vec::new, |state| state.base_paths.clone());
        let tracked = if self.lessee.recovery.build_cache.enabled {
            tracked_paths(sandbox, task, &base_paths).await
        } else {
            std::collections::BTreeSet::new()
        };
        let quiesced = quiesce_task(
            sandbox,
            self.lessee.staging.root(),
            lineage.map(Lineage::head),
        )
        .await?;
        let saved = Capture {
            plane: &self.lessee.plane,
            transfers: &self.lessee.recovery.transfers,
            run: &self.ids.run,
            workspace: scope,
            fence: self.payload.fencing_token,
            task,
            taken,
            mode: CheckpointMode::Incremental,
            base: state.and_then(|state| state.base.as_ref()),
            stop,
            lineage,
            slot: None,
            build_cache: Some(BuildCachePolicy {
                settings: &self.lessee.recovery.build_cache,
                tracked: &tracked,
            }),
        }
        .run_over(Some(&QuiesceSource(&*quiesced)), history, base_paths)
        .await;
        let head = committed(saved.as_ref().ok().map(|(plan, _)| plan));
        release(quiesced, head.as_ref()).await;
        saved
    }

    pub(super) async fn retry_reused_base_capture(
        &self,
        sandbox: &dyn Sandbox,
        recovery: Option<&DurableTaskState>,
        taken: &Taken,
        task: afr_agent::DurableTaskRecovery,
        stop: &CancellationToken,
        lineage: &mut Option<Lineage>,
    ) -> Result<afr_agent::RecoverySave> {
        let scope = Uuid7::parse(&self.payload.event.workspace_id)?;
        let digest = af_core::etag::sha256_hex(&task.history);
        let captured = self
            .capture_task_quiesce(
                sandbox,
                recovery,
                &scope,
                taken,
                &task.task,
                task.history,
                None,
                stop,
            )
            .await;
        durable_task_receipt(
            &self.ids.run,
            &self.payload.event.turn_id,
            self.payload.fencing_token,
            captured,
            digest,
            lineage,
        )
    }
}

/// Whether a delta save over a reused sibling base missed a chunk whose local
/// file (such as `.git/index`) differed from the sibling's committed base.
pub(super) fn is_missing_reused_base_chunk(failure: &crate::Error) -> bool {
    matches!(
        failure.kind(),
        error::ErrorKind::Config { detail } if *detail == "checkpoint chunk vanished before its upload"
    )
}

/// The generation a save committed, which its quiesce is released as; none for
/// a save that skipped or failed.
pub(super) fn committed_save(saved: &Result<afr_agent::RecoverySave>) -> Option<Uuid7> {
    let Ok(afr_agent::RecoverySave::Committed(receipt)) = saved else {
        return None;
    };
    let id = match &receipt.checkpoint {
        afr_agent::CommittedRecovery::Turn(descriptor) => descriptor.checkpoint_id.0.as_str(),
        afr_agent::CommittedRecovery::DurableTask { checkpoint_id, .. } => checkpoint_id.as_str(),
    };
    Uuid7::parse(id).ok()
}

/// Converts a durable-task capture result into a committed receipt or skip.
pub(super) fn durable_task_receipt(
    run_id: &Uuid7,
    turn_id: &str,
    fencing_token: u64,
    captured: Result<(CheckpointPlan, Option<Lineage>)>,
    digest: String,
    lineage_slot: &mut Option<Lineage>,
) -> Result<afr_agent::RecoverySave> {
    match captured {
        Ok((plan, lineage)) => {
            *lineage_slot = lineage;
            Ok(afr_agent::RecoverySave::Committed(Box::new(
                afr_agent::RecoveryReceipt {
                    run_id: run_id.to_string(),
                    turn_id: turn_id.to_owned(),
                    fencing_token,
                    checkpoint: afr_agent::CommittedRecovery::DurableTask {
                        checkpoint_id: plan.checkpoint_id,
                        generation: plan.generation,
                        history_digest: digest,
                    },
                },
            )))
        }
        Err(failure) => skip_durable_task(failure),
    }
}

/// A task save that failed: a limit or an outage skips this boundary, and the
/// next one saves again; the run's final checkpoint still decides whether the
/// task blocks. Anything else stops the run.
pub(super) fn skip_durable_task(failure: crate::Error) -> Result<afr_agent::RecoverySave> {
    use af_core::error_code;
    use afr_agent::{RecoverySave, RecoverySkip};

    if matches!(
        failure.code(),
        error_code::DURABLE_TASK_LIMIT_EXHAUSTED | error_code::RUN_CHECKPOINT_LIMIT
    ) {
        return Ok(RecoverySave::Skipped(RecoverySkip::Limit));
    }
    if failure.is_retryable()
        || matches!(
            failure.code(),
            error_code::DURABLE_TASK_STORAGE_UNAVAILABLE | error_code::RUN_CHECKPOINT_UNAVAILABLE
        )
    {
        // The record is the skip; the outage that caused it is its cause.
        let error_code = error_code::RUN_CHECKPOINT_UNAVAILABLE;
        let cause_error_code = failure.code();
        tracing::warn!(
            event = "task_checkpoint_skipped",
            %error_code,
            %cause_error_code
        );
        return Ok(RecoverySave::Skipped(RecoverySkip::Unavailable));
    }
    Err(failure)
}
