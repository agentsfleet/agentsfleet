//! Native task files and base custody remain separate from event-owned recovery.
//! Files cross through a stage on the host and the guest agent's `import` and
//! `export`, never a host path into the workspace.
//!
//! A fresh checkout is proved from its export, then retained through the
//! quiesce every task save takes.

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointMode, DurableTaskContext, DurableTaskTarget};
use afr_engine::Sandbox;
use zeroize::Zeroizing;

use super::{
    Run,
    quiesce::{QuiesceSource, release},
    recovery::{State, quiesce_task, recovered_history, verify_fresh_checkout},
};
use crate::{
    Result,
    recovery::{Capture, FileSlot, Landing, Restore, Taken},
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
            && let DurableTaskTarget::ExistingPr {
                repository, head, ..
            } = &task.target
        {
            let staged = self.lessee.staging.stage(sandbox.id())?;
            let disk_bytes = sandbox.granted().limits().disk_bytes;
            staged.export(sandbox.agent(), disk_bytes).await?;
            verify_fresh_checkout(staged.path(), repository, head).await?;
            drop(staged);
            let mut state = self.native_base(task, sandbox, scope, taken, slot).await?;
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
            return Ok(state);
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
            return Ok(State {
                turn: None,
                history: Some(recovered_history(task, &restored.plan, &restored.history)),
                base: Some(restored.plan),
                base_paths: restored.base_paths,
                saved: None,
            });
        }
        if let DurableTaskTarget::ExistingPr {
            repository, head, ..
        } = &task.target
        {
            let staged = self.lessee.staging.stage(sandbox.id())?;
            let disk_bytes = sandbox.granted().limits().disk_bytes;
            staged.export(sandbox.agent(), disk_bytes).await?;
            verify_fresh_checkout(staged.path(), repository, head).await?;
            drop(staged);
            return self.native_base(task, sandbox, scope, taken, slot).await;
        }
        Ok(State {
            turn: None,
            history: None,
            base: None,
            base_paths: Vec::new(),
            saved: None,
        })
    }

    async fn native_base(
        &self,
        task: &DurableTaskContext<'static>,
        sandbox: &dyn Sandbox,
        scope: &Uuid7,
        taken: &Taken,
        slot: Option<&FileSlot<'_>>,
    ) -> Result<State> {
        let quiesced = quiesce_task(sandbox, self.lessee.staging.root(), None).await?;
        let base = Capture {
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
        }
        .run(
            Some(&QuiesceSource(&*quiesced)),
            Zeroizing::new(Vec::new()),
            Vec::new(),
        )
        .await;
        // A base is no generation of the task's: the first save over it
        // walks the whole workspace again.
        release(quiesced, None).await;
        let base = base?;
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
        Ok(State {
            turn: None,
            history: None,
            base: Some(base),
            base_paths,
            saved: None,
        })
    }
}
