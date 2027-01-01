//! Private SQL projections are checked before producing protocol values.

use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, execution,
        row::{counter, small_counter, sql_counter},
        storage::registration::ObjectScope,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointLink, CheckpointMode, CheckpointPin, CheckpointPlan, CheckpointTransferPurpose,
};
use sqlx::PgConnection;
use std::borrow::Cow;

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Plan {
    pub id: Uuid7,
    pub durable_task_id: Uuid7,
    pub workspace_id: Uuid7,
    pub generation: i64,
    pub durable_task_generation: i64,
    pub stop_generation: i64,
    pub mode: String,
    pub repository: Option<String>,
    pub scope_id: Option<Uuid7>,
    #[sqlx(rename = "checkpoint_base_id")]
    pub base_id: Option<Uuid7>,
    /// The generation this plan's pages are a delta against; none for a full manifest.
    #[sqlx(rename = "parent_checkpoint_id")]
    pub parent_id: Option<Uuid7>,
    /// The generations its pages are a delta through, full first: read by
    /// [`Plan::load`] for a plan with a parent.
    #[sqlx(skip)]
    pub chain: Vec<CheckpointLink>,
    pub format_version: i32,
    /// The cipher this plan's new objects are sealed under, as recorded.
    pub cipher: String,
    pub toolbox_digest: String,
    /// The engine the files were taken in; none when the task ran with no
    /// sandbox.
    pub engine: Option<String>,
    pub guest_agent_digest: Option<String>,
    pub page_count: i32,
    pub page_ids: Vec<Uuid7>,
    pub upload_budget_bytes: i64,
    pub uploaded_bytes: i64,
    pub base_page_ids: Vec<Uuid7>,
    pub base_manifest_root: Option<String>,
    pub base_commit_oid: Option<String>,
    pub logical_bytes: i64,
    pub entry_count: i32,
    pub manifest_root: Option<String>,
    pub history_digest: Option<String>,
    pub covered_input_sequence: i64,
    pub effect_watermark: i64,
    pub owner_run_id: Uuid7,
    pub owner_fence: i64,
    /// The transfer deadline: uploads and the writer pin end here.
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub expires_at: jiff::Timestamp,
    pub ready: bool,
    pub abandoned: bool,
}

impl Plan {
    pub(super) async fn load(
        connection: &mut PgConnection,
        id: &Uuid7,
        task: &Uuid7,
    ) -> Result<Self> {
        Self::load_with(connection, id, task, include_str!("sql/plan.sql")).await
    }

    /// Loads the plan under a `FOR SHARE` lock so concurrent read-only file
    /// requests never serialize behind each other while still blocking purge.
    pub(super) async fn load_shared(
        connection: &mut PgConnection,
        id: &Uuid7,
        task: &Uuid7,
    ) -> Result<Self> {
        Self::load_with(connection, id, task, include_str!("sql/plan_shared.sql")).await
    }

    async fn load_with(
        connection: &mut PgConnection,
        id: &Uuid7,
        task: &Uuid7,
        sql: &'static str,
    ) -> Result<Self> {
        let mut plan: Self = sqlx::query_as(sql)
            .bind(id)
            .bind(task)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("lock task checkpoint plan"))?
            .ok_or(DurableTaskRefusal::NotFound)?;
        if plan.parent_id.is_some() {
            plan.chain = super::chain::links(connection, &plan.id)
                .await?
                .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        }
        Ok(plan)
    }

    pub(super) fn lock_scope_key(&self) -> String {
        self.repository.as_deref().map_or_else(
            || self.durable_task_id.as_str().to_owned(),
            |repo| format!("{}:{repo}", self.workspace_id),
        )
    }

    pub(super) fn mode(&self) -> Result<CheckpointMode> {
        match self.mode.as_str() {
            "retain_base" => Ok(CheckpointMode::RetainBase),
            "incremental" => Ok(CheckpointMode::Incremental),
            _ => Err(DurableTaskRefusal::CheckpointIncompatible.into()),
        }
    }

    // A reader may inspect a ready retained base through its task-scoped plan.
    // Only incremental checkpoints are installed as a task recovery boundary.
    pub(super) fn compatible(
        &self,
        owned: &execution::Owned,
        purpose: CheckpointTransferPurpose,
    ) -> Result<()> {
        let version = counter(self.durable_task_generation, "checkpoint task generation")?;
        if self.abandoned
            || u32::try_from(self.format_version).ok()
                != Some(af_wire::durable_task::CHECKPOINT_FORMAT)
            || version > owned.snapshot.context.generation
            || purpose == CheckpointTransferPurpose::Upload
                && (self.ready
                    || version != owned.snapshot.context.generation
                    || self.stop_generation
                        != sql_counter(owned.snapshot.context.stop_generation, "stop generation")?)
            || purpose == CheckpointTransferPurpose::Restore && !self.ready
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        Ok(())
    }

    pub(super) fn object_scope(&self) -> Result<ObjectScope<'_>> {
        match (self.repository.as_deref(), self.scope_id.as_ref()) {
            (Some(repository), None) => Ok(ObjectScope::Repository(repository)),
            (None, Some(scope_id)) => Ok(ObjectScope::Scope(scope_id)),
            _ => Err(DurableTaskRefusal::CheckpointIncompatible.into()),
        }
    }

    /// The wire AAD namespace: the external repository spelling, or `"api:<fleet_id>"`.
    pub(super) fn namespace(&self) -> Result<Cow<'_, str>> {
        Ok(match self.object_scope()? {
            ObjectScope::Repository(repository) => Cow::Borrowed(repository),
            ObjectScope::Scope(fleet_id) => Cow::Owned(format!("api:{fleet_id}")),
        })
    }

    pub(super) fn wire(&self, pin: &Pin, replayed: bool) -> Result<CheckpointPlan> {
        if usize::try_from(self.page_count).ok() != Some(self.page_ids.len()) {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        Ok(CheckpointPlan {
            checkpoint_id: self.id.clone().into(),
            generation: counter(self.generation, "checkpoint generation")?,
            parent: self.parent_id.clone().map(String::from),
            chain: self.chain.clone(),
            base_id: self.base_id.clone().map(String::from),
            mode: self.mode()?,
            repository: self.namespace()?.into_owned(),
            format_version: small_counter(self.format_version, "checkpoint format_version")?,
            toolbox_digest: self.toolbox_digest.clone(),
            sandbox: super::sandbox::recorded(
                self.engine.as_deref(),
                self.guest_agent_digest.as_deref(),
                DurableTaskRefusal::CheckpointIncompatible,
            )?,
            page_ids: self.page_ids.iter().cloned().map(String::from).collect(),
            base_page_ids: self
                .base_page_ids
                .iter()
                .cloned()
                .map(String::from)
                .collect(),
            base_manifest_root: self.base_manifest_root.clone(),
            base_commit_oid: self.base_commit_oid.clone(),
            manifest_root: self.manifest_root.clone(),
            history_digest: self.history_digest.clone(),
            covered_input_sequence: counter(
                self.covered_input_sequence,
                "checkpoint input sequence",
            )?,
            effect_watermark: counter(self.effect_watermark, "checkpoint effect watermark")?,
            expires_at: self.expires_at,
            pin: pin.wire()?,
            replayed,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Pin {
    pub id: Uuid7,
    pub kind: String,
    pub owner_run_id: Uuid7,
    pub owner_fence: i64,
    pub durable_task_generation: i64,
    pub stop_generation: i64,
    pub resource_version: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub expires_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    #[sqlx(rename = "operation_expires_at")]
    pub operation_deadline: jiff::Timestamp,
    pub released: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub checked_at: jiff::Timestamp,
}

impl Pin {
    pub(super) fn wire(&self) -> Result<CheckpointPin> {
        Ok(CheckpointPin {
            id: self.id.clone().into(),
            resource_version: counter(self.resource_version, "pin version")?,
            operation_deadline: self.operation_deadline,
            expires_at: self.expires_at,
        })
    }
}

#[cfg(test)]
#[path = "row_tests.rs"]
mod tests;
