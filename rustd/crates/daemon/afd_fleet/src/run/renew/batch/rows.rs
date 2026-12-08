//! The frame's run rows: taken from what the session kept, or read once.

use std::collections::HashMap;

use af_core::id::Uuid7;
use af_wire::report::RenewRequest;
use jiff::Timestamp;

use crate::error::{Result, query};
use crate::run::pull::RunService;
use crate::run::renew::Renewing;
use crate::run::sql;

/// What query failures name the pre-read as.
const CONTEXT_READ: &str = "renewal batch read";

/// One run as the pre-read found it.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct Found {
    pub(super) id: Uuid7,
    pub(super) status: String,
    pub(super) cancelled: bool,
    pub(super) tenant_id: Uuid7,
    pub(super) workspace_id: Uuid7,
    pub(super) fleet_id: Uuid7,
    pub(super) posture: String,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) durable_task_id: Option<Uuid7>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(super) created_at: Timestamp,
    pub(super) catalogue_version: i64,
}

impl Found {
    pub(super) fn renewing(&self) -> Renewing {
        Renewing {
            cancelled: self.cancelled,
            tenant_id: self.tenant_id.clone(),
            fleet_id: self.fleet_id.clone(),
            workspace_id: self.workspace_id.clone(),
            posture: self.posture.clone(),
            provider: self.provider.clone(),
            model: self.model.clone(),
            status: self.status.clone(),
            is_durable_task: self.durable_task_id.is_some(),
            catalogue_version: Some(self.catalogue_version),
        }
    }
}

/// Partitioned cached frame: plain chat runs stay in the batch statement,
/// while durable tasks (`facts.durable_task` or `reported: None` after a cache
/// rebuild) route to `Answer::PerRun` without evicting sibling chat runs.
pub(super) struct KeptPartition {
    pub(super) found: Vec<Found>,
    pub(super) uncached: Vec<Uuid7>,
}

impl RunService {
    /// Partitions the frame from what the session kept and the catalogue
    /// version the replica last read, or returns `None` when the catalogue
    /// version is unknown or no plain chat run is cached (forcing a single
    /// pre-read). The batch statement guards every fact taken here and reads
    /// status and cancel marks under its locks.
    pub(super) fn kept_rows(
        &self,
        runs: &[(Uuid7, RenewRequest)],
        kept: &HashMap<Uuid7, crate::run::Reported>,
    ) -> Option<KeptPartition> {
        let catalogue_version = self.runs.latest().known()?;
        let mut found = Vec::with_capacity(runs.len());
        let mut uncached = Vec::new();
        for (run_id, _request) in runs {
            match kept.get(run_id) {
                Some(facts) if !facts.durable_task => found.push(Found {
                    id: run_id.clone(),
                    status: sql::RUN_STATUS_ACTIVE.to_owned(),
                    cancelled: false,
                    tenant_id: facts.tenant_id.clone(),
                    workspace_id: facts.workspace_id.clone(),
                    fleet_id: facts.fleet_id.clone(),
                    posture: facts.posture.clone(),
                    provider: facts.provider.clone(),
                    model: facts.model.clone(),
                    durable_task_id: None,
                    created_at: facts.run_created_at,
                    catalogue_version,
                }),
                Some(_) | None => uncached.push(run_id.clone()),
            }
        }
        if found.is_empty() {
            return None;
        }
        Some(KeptPartition { found, uncached })
    }

    /// The frame's rows as the pre-read answers them, which also tells the
    /// replica the catalogue version.
    pub(super) async fn read_renewals(
        &self,
        runner_id: &Uuid7,
        runs: &[(Uuid7, RenewRequest)],
    ) -> Result<Vec<Found>> {
        let ids: Vec<&Uuid7> = runs.iter().map(|(id, _request)| id).collect();
        let found: Vec<Found> = sqlx::query_as(sql::renew::SELECT_RENEWALS)
            .bind(&ids)
            .bind(runner_id)
            .fetch_all(&mut *self.runs.pool().acquire().await?)
            .await
            .map_err(query(CONTEXT_READ))?;
        for row in &found {
            self.runs.latest().observe(row.catalogue_version);
        }
        Ok(found)
    }
}
