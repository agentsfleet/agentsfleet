//! Native task files and base custody remain separate from event-owned recovery.
//! Files cross through a stage on the host and the guest agent's `import` and
//! `export`, never a host path into the workspace.
//!
//! A fresh checkout is proved from its export, then retained as the sandbox
//! holds its workspace: the exported tree, or the chunks of its volume.

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointMode, DurableTaskContext, DurableTaskTarget};
use afr_engine::Sandbox;
use zeroize::Zeroizing;

use super::{
    Run,
    recovery::{State, recovered_history, verify_fresh_checkout},
    task_workspace::TaskWorkspace,
};
use crate::{
    Result,
    recovery::{Capture, Landing, Restore, Retained, Taken},
};

impl Run<'_> {
    pub(super) async fn native_workspace(
        &self,
        task: &DurableTaskContext<'static>,
        sandbox: &dyn Sandbox,
        scope: &Uuid7,
        taken: &Taken,
    ) -> Result<State> {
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
                toolbox: &taken.toolbox,
                stop: &self.interrupt,
            }
            .run(Some(landing))
            .await?;
            return Ok(State {
                turn: None,
                history: Some(recovered_history(task, &restored.plan, &restored.history)),
                base: Some(restored.plan),
                retained: restored.retained,
                restored: restored.lineage,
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
            let workspace = TaskWorkspace::over(self, sandbox, staged).await?;
            let retained = self.native_base(task, &workspace, scope, taken).await;
            // A base is no generation of the task's: the first save over
            // it reads the whole workspace again.
            workspace.release(None).await;
            let state = retained?;
            keep_cut(sandbox, &state.retained).await?;
            return Ok(state);
        }
        Ok(State {
            turn: None,
            history: None,
            base: None,
            retained: Retained::default(),
            restored: None,
        })
    }

    async fn native_base(
        &self,
        task: &DurableTaskContext<'static>,
        workspace: &TaskWorkspace<'_>,
        scope: &Uuid7,
        taken: &Taken,
    ) -> Result<State> {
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
        }
        .run(
            Some(&workspace.source()),
            Zeroizing::new(Vec::new()),
            Retained::default(),
        )
        .await?;
        let retained = Restore {
            plane: &self.lessee.plane,
            transfers: &self.lessee.recovery.transfers,
            run: &self.ids.run,
            workspace: scope,
            fence: self.payload.fencing_token,
            task,
            toolbox: &taken.toolbox,
            stop: &self.interrupt,
        }
        .retained(&base)
        .await?;
        Ok(State {
            turn: None,
            history: None,
            base: Some(base),
            retained,
            restored: None,
        })
    }
}

/// Holds `sandbox`'s volume to the chunk size `retained`'s base was cut
/// into. A base another runner retained keeps its size, whatever this
/// runner's own setting, so the task's chain names one size.
async fn keep_cut(sandbox: &dyn Sandbox, retained: &Retained) -> Result<()> {
    let (Some(chunk_bytes), Some(snapshots)) = (retained.block_bytes, sandbox.snapshots()) else {
        return Ok(());
    };
    let cut = snapshots.cut_as(chunk_bytes).await;
    cut.map_err(|source| crate::error::boundary("the task's volume could not be cut", source))
}
