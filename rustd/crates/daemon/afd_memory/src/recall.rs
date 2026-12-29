//! Recall past the run-start memory window: semantic backend hits first, then
//! Postgres substring fallback only when either bucket still needs rows.

use std::borrow::Cow;
use std::collections::HashSet;
use std::time::Instant;

use af_core::id::Uuid7;
use af_observability::metrics::label::memory::{
    MemoryBackendKind, MemoryOpOutcome, MemoryOperation,
};
use af_observability::producers::memory as memory_metrics;
use af_wire::memory::{MemoryDelta, MemoryRecallResponse, SharedMemory, Visibility};
use afd_api_wire::fleet::MemoryAccess;

use crate::access::Access;
use crate::backend::{MemoryBackend, MemoryHit, MemoryScope, log_degraded};
use crate::error::Result;
use crate::memories::Memories;
use crate::record::{Owner, Record};
use crate::window::SEMANTIC_CATEGORY;

impl Memories {
    /// Entries of `fleet`'s holding `query`, and — for a granted reader — the
    /// workspace's shared ones, semantic backend hits first, then Postgres rows,
    /// at most `limit` of each.
    ///
    /// # Errors
    /// Refuses a fleet that is gone and reports a store that would not answer.
    pub async fn recall(
        &self,
        fleet: &Uuid7,
        query: &str,
        limit: usize,
    ) -> Result<MemoryRecallResponse<'static>> {
        let Access { workspace, grants } = self.access(fleet).await?;
        self.recall_scoped(fleet, &workspace, grants, query, limit)
            .await
    }

    /// As [`Self::recall`], under the workspace and grants a statement in the
    /// caller's pass already read.
    ///
    /// Never takes a caller-held database connection because semantic recall
    /// may perform external embedding HTTP calls and resolve shared writer
    /// names on its own pool checkouts.
    ///
    /// # Errors
    /// Reports a store that would not answer.
    pub async fn recall_scoped(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        grants: MemoryAccess,
        query: &str,
        limit: usize,
    ) -> Result<MemoryRecallResponse<'static>> {
        let mut memory: Vec<MemoryDelta<'static>> = Vec::new();
        let mut shared: Vec<SharedMemory<'static>> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some(backend) = self.backend() {
            self.recall_backend(
                backend.as_ref(),
                workspace,
                fleet,
                grants.read,
                query,
                limit,
                &mut seen,
                &mut memory,
                &mut shared,
            )
            .await;
        }
        let need_own = memory.len() < limit;
        let need_shared = grants.read && shared.len() < limit;
        if need_own || need_shared {
            let owner = Owner { workspace, fleet };
            let records = self
                .store()
                .search(owner, need_shared, query, limit)
                .await?;
            let (own_pg, other_pg): (Vec<Record>, Vec<Record>) = records
                .into_iter()
                .partition(|record| record.written_by(fleet));
            if need_own {
                append_pg_own(own_pg, limit, &mut seen, &mut memory);
            }
            if need_shared {
                let unseen_shared = other_pg
                    .into_iter()
                    .filter(|record| !seen.contains(&record.content))
                    .collect();
                append_pg_shared(
                    self.named(workspace, unseen_shared).await?,
                    limit,
                    &mut seen,
                    &mut shared,
                );
            }
        }
        Ok(MemoryRecallResponse { memory, shared })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper recording search latency and merging semantic hits"
    )]
    async fn recall_backend(
        &self,
        backend: &dyn MemoryBackend,
        workspace: &Uuid7,
        fleet: &Uuid7,
        include_shared: bool,
        query: &str,
        limit: usize,
        seen: &mut HashSet<String>,
        memory: &mut Vec<MemoryDelta<'static>>,
        shared: &mut Vec<SharedMemory<'static>>,
    ) {
        let scope = MemoryScope {
            workspace_id: workspace.clone(),
            fleet_id: fleet.clone(),
            include_shared,
        };
        let backend_kind = MemoryBackendKind::of(backend.name());
        let search_started = Instant::now();
        match backend
            .search(&scope, query, limit, self.recall_timeout())
            .await
        {
            Ok(hits) => {
                memory_metrics::search_observed(
                    backend_kind,
                    MemoryOpOutcome::Ok,
                    search_started.elapsed(),
                );
                self.collect_recall_hits(workspace, fleet, hits, limit, seen, memory, shared)
                    .await;
            }
            Err(err) => {
                memory_metrics::search_observed(
                    backend_kind,
                    err.metric_outcome(),
                    search_started.elapsed(),
                );
                log_degraded(MemoryOperation::Recall, &err);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal accumulator helper separating backend hit merging from Postgres fallback"
    )]
    async fn collect_recall_hits(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        hits: Vec<MemoryHit>,
        limit: usize,
        seen: &mut HashSet<String>,
        memory: &mut Vec<MemoryDelta<'static>>,
        shared: &mut Vec<SharedMemory<'static>>,
    ) {
        let writer_ids = distinct_ids(hits.iter().filter_map(|hit| {
            let writer = is_other_fleet(hit, fleet)
                .then_some(hit.writer_fleet_id.as_deref())
                .flatten()?;
            Uuid7::parse(writer).ok()
        }));
        let names = self
            .directory()
            .names(workspace, &writer_ids)
            .await
            .unwrap_or_default();
        for hit in hits {
            if !seen.insert(hit.content.clone()) {
                continue;
            }
            if is_other_fleet(&hit, fleet) {
                if shared.len() < limit {
                    let writer_id = hit.writer_fleet_id.unwrap_or_default();
                    let writer_name = Uuid7::parse(&writer_id)
                        .ok()
                        .and_then(|id| names.get(&id).cloned())
                        .unwrap_or_default();
                    shared.push(SharedMemory {
                        writer_fleet_name: Cow::Owned(writer_name),
                        writer_fleet_id: Cow::Owned(writer_id),
                        updated_at: af_core::clock::now(),
                        key: Cow::Owned(hit.id),
                        content: Cow::Owned(hit.content),
                        category: Cow::Borrowed(SEMANTIC_CATEGORY),
                    });
                }
            } else if memory.len() < limit {
                memory.push(hit_to_delta(hit));
            }
        }
    }

    /// `others` as shared entries, each naming its writer; queries only the
    /// distinct writers present in `others` and skips Postgres when empty.
    async fn named(
        &self,
        workspace: &Uuid7,
        others: Vec<Record>,
    ) -> Result<Vec<SharedMemory<'static>>> {
        if others.is_empty() {
            return Ok(Vec::new());
        }
        let writer_ids = distinct_ids(others.iter().map(|record| record.fleet.clone()));
        let names = self.directory().names(workspace, &writer_ids).await?;
        Ok(others
            .into_iter()
            .map(|record| SharedMemory {
                writer_fleet_name: Cow::Owned(
                    names.get(&record.fleet).cloned().unwrap_or_default(),
                ),
                writer_fleet_id: Cow::Owned(record.fleet.as_str().to_owned()),
                updated_at: record.updated_at,
                key: Cow::Owned(record.key),
                content: Cow::Owned(record.content),
                category: Cow::Owned(record.category),
            })
            .collect())
    }
}

fn distinct_ids(ids: impl Iterator<Item = Uuid7>) -> Vec<Uuid7> {
    let mut seen = HashSet::new();
    ids.filter(|id| seen.insert(id.clone())).collect()
}

fn is_other_fleet(hit: &MemoryHit, fleet: &Uuid7) -> bool {
    hit.writer_fleet_id
        .as_deref()
        .is_some_and(|writer| writer != fleet.as_str())
}

fn hit_to_delta(hit: MemoryHit) -> MemoryDelta<'static> {
    MemoryDelta {
        key: Cow::Owned(hit.id),
        content: Cow::Owned(hit.content),
        category: Cow::Borrowed(SEMANTIC_CATEGORY),
        visibility: if hit.shared {
            Visibility::Workspace
        } else {
            Visibility::Fleet
        },
    }
}

fn append_pg_own(
    records: Vec<Record>,
    limit: usize,
    seen: &mut HashSet<String>,
    memory: &mut Vec<MemoryDelta<'static>>,
) {
    for record in records {
        if memory.len() >= limit {
            break;
        }
        if seen.insert(record.content.clone()) {
            memory.push(record.into_delta());
        }
    }
}

fn append_pg_shared(
    entries: Vec<SharedMemory<'static>>,
    limit: usize,
    seen: &mut HashSet<String>,
    shared: &mut Vec<SharedMemory<'static>>,
) {
    for entry in entries {
        if shared.len() >= limit {
            break;
        }
        if seen.insert(entry.content.as_ref().to_owned()) {
            shared.push(entry);
        }
    }
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;
