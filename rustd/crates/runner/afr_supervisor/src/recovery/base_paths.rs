//! The retained base's path list, read under a reader pin released on exit.

use super::{Object, Restore, Session};
use crate::{Result, error};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointAuthorizationInput, CheckpointMode, CheckpointPlan,
    CheckpointTransferPurpose, DecisionDurableTaskVersion,
};

impl Restore<'_> {
    /// Inspect the authenticated retained manifest, including on cross-task reuse.
    pub(crate) async fn base_paths(&self, base: &CheckpointPlan) -> Result<Vec<String>> {
        let checkpoint = Uuid7::parse(&base.checkpoint_id)?;
        let task = DecisionDurableTaskVersion {
            durable_task_id: self.task.durable_task_id.to_string(),
            generation: self.task.generation,
        };
        let response = self
            .plane
            .durable_task_checkpoint_authorizations(
                self.run,
                &checkpoint,
                &CheckpointAuthorizationInput {
                    fencing_token: self.fence,
                    durable_task: task.clone(),
                    purpose: CheckpointTransferPurpose::Restore,
                    pin_id: None,
                    object_ids: Vec::new(),
                },
            )
            .await?;
        let unexpected = !response.objects.is_empty();
        // Wrapped so each unexpected object's data key is wiped as it drops.
        response
            .objects
            .into_iter()
            .map(Object::from)
            .for_each(drop);
        let plan = response.plan;
        if unexpected
            || plan.checkpoint_id != base.checkpoint_id
            || plan.base_id != base.base_id
            || plan.format_version != CHECKPOINT_FORMAT
            || plan.toolbox_digest != base.toolbox_digest
            || plan.mode != CheckpointMode::RetainBase
            || plan.manifest_root != base.manifest_root
        {
            return Err(error::config(
                "retained base inspection changed native identity",
            ));
        }
        let pin = plan.pin.id.clone();
        let paths = self.base_entries(plan, task).await;
        self.release(&checkpoint, &pin).await;
        paths
    }

    /// Reads every page of the retained base `plan` names; its paths.
    async fn base_entries(
        &self,
        plan: CheckpointPlan,
        task: DecisionDurableTaskVersion,
    ) -> Result<Vec<String>> {
        let mut progress = super::progress::Progress::default();
        let mut session = Session {
            plane: self.plane,
            run: self.run,
            workspace: self.workspace,
            fence: self.fence,
            task,
            activity_id: plan.checkpoint_id.clone(),
            plan,
            progress: &mut progress,
            transfers: self.transfers.clone(),
            stop: self.stop,
            authorized: super::authorized::Authorized::default(),
        };
        let ids = session.plan.page_ids.clone();
        let expected = session
            .plan
            .manifest_root
            .clone()
            .ok_or_else(|| error::config("retained base is incomplete"))?;
        let mut entries = af_chunk_store::Resolved::default();
        let (history, _trimmed) = session.pages(&ids, &expected, &mut entries, &mut 0).await?;
        if !history.is_empty() {
            return Err(error::config("retained base manifest is incompatible"));
        }
        Ok(entries.into_entries().into_keys().collect())
    }
}
