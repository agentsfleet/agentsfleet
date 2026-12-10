//! What a run is seeded with, and what a recall past that window finds.
//!
//! The fleet's own entries spend [`LOAD_WINDOW_BYTES`] under the window's
//! rule; a granted reader's shared entries then spend [`LOAD_SHARED_BYTES`],
//! newest first, each naming the fleet that wrote it.

use std::borrow::Cow;
use std::collections::HashSet;

use af_core::id::Uuid7;
use af_wire::memory::{
    LOAD_SHARED_BYTES, LOAD_WINDOW_BYTES, MemoryDelta, MemoryLoadResponse, MemoryRecallResponse,
    SharedMemory, Visibility,
};
use afd_api_wire::fleet::MemoryAccess;

use crate::access::Access;
use crate::backend::{MemoryHit, MemoryScope, log_degraded};
use crate::error::Result;
use crate::memories::Memories;
use crate::record::{Owner, Record};
use crate::window::{self, SEMANTIC_CATEGORY, Window};

/// A run was seeded with a memory window.
const EVENT_LOADED: &str = "memory_loaded";
/// Seed query sent to the semantic backend on `Down::Run`.
const SEED_QUERY: &str = "standing operational context facts deployments preferences";
/// Maximum semantic hits merged into `Down::Run` seed payload.
const SEED_HIT_LIMIT: usize = 8;

impl Memories {
    /// The window that seeds one run of `fleet`.
    ///
    /// # Errors
    /// Refuses a fleet that is gone and reports a store that would not answer.
    pub async fn load(&self, fleet: &Uuid7) -> Result<MemoryLoadResponse<'static>> {
        let Access { workspace, grants } = self.access(fleet).await?;
        self.load_scoped(fleet, &workspace, grants).await
    }

    /// The window that seeds one run of `fleet`, under the workspace and grants
    /// a statement in the caller's pass already read.
    ///
    /// The run path's assignment returns both memory flags beside the fleet's
    /// workspace, so the window follows a grant change on the next run with
    /// no read of its own and no cache to go stale.
    ///
    /// # Errors
    /// Reports a store that would not answer.
    pub async fn load_scoped(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        grants: MemoryAccess,
    ) -> Result<MemoryLoadResponse<'static>> {
        let workspace = workspace.clone();
        let owner = Owner {
            workspace: &workspace,
            fleet,
        };
        let entries = self.store().window_named(owner, grants.read).await?;
        let mut own = Vec::new();
        let mut shared = Vec::new();
        for entry in entries {
            if entry.record.written_by(fleet) {
                own.push(entry.record);
            } else {
                shared.push(SharedMemory {
                    writer_fleet_name: Cow::Owned(entry.writer_fleet_name),
                    writer_fleet_id: Cow::Owned(entry.record.fleet.as_str().to_owned()),
                    updated_at: entry.record.updated_at,
                    key: Cow::Owned(entry.record.key),
                    content: Cow::Owned(entry.record.content),
                    category: Cow::Owned(entry.record.category),
                });
            }
        }
        let held = own.len();
        let Window { mut kept, dropped } = window::select(
            own.into_iter().map(Record::into_delta).collect(),
            LOAD_WINDOW_BYTES,
        );
        self.merge_semantic_seed(&workspace, fleet, grants.read, &mut kept)
            .await;
        shared.truncate(window::prefix_within(
            shared.iter().map(SharedMemory::bytes),
            LOAD_SHARED_BYTES,
        ));

        // Hoisted for the `log` bridge's duplicated field expressions. The
        // content is never logged — only the tallies and the scope.
        let fleet_id = fleet.as_str();
        let (loaded, dropped_count) = (kept.len(), dropped.len());
        let dropped_bytes = window::total_bytes(&dropped);
        let shared_count = shared.len();
        {
            let (dropped, shared, event, message) = (
                &dropped_count,
                &shared_count,
                &EVENT_LOADED,
                format_args!("a run was seeded with its memory window; the rest stays durable"),
            );
            tracing::debug!(
                message,
                fleet_id,
                held,
                loaded,
                dropped,
                dropped_bytes,
                shared,
                event
            );
        };
        Ok(MemoryLoadResponse {
            memory: kept,
            shared,
            publish: grants.publish,
        })
    }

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
        let owner = Owner {
            workspace: &workspace,
            fleet,
        };
        let records = self
            .store()
            .search(owner, grants.read, query, limit)
            .await?;
        let (own_pg, other_pg): (Vec<Record>, Vec<Record>) = records
            .into_iter()
            .partition(|record| record.written_by(fleet));

        let mut memory: Vec<MemoryDelta<'static>> = Vec::new();
        let mut shared: Vec<SharedMemory<'static>> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some(backend) = self.backend() {
            let scope = MemoryScope {
                workspace_id: workspace.clone(),
                fleet_id: fleet.clone(),
                include_shared: grants.read,
            };
            match backend
                .search(&scope, query, limit, self.recall_timeout())
                .await
            {
                Ok(hits) => {
                    self.collect_recall_hits(
                        &workspace,
                        fleet,
                        hits,
                        limit,
                        &mut seen,
                        &mut memory,
                        &mut shared,
                    )
                    .await;
                }
                Err(err) => log_degraded("recall", &err),
            }
        }
        append_pg_own(own_pg, limit, &mut seen, &mut memory);
        append_pg_shared(
            self.named(&workspace, other_pg).await?,
            limit,
            &mut seen,
            &mut shared,
        );
        Ok(MemoryRecallResponse { memory, shared })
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
        let names = if hits.iter().any(|h| is_other_fleet(h, fleet)) {
            self.directory().names(workspace).await.unwrap_or_default()
        } else {
            std::collections::HashMap::new()
        };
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
                        key: Cow::Owned(format!("mem0:{}", hit.id)),
                        content: Cow::Owned(hit.content),
                        category: Cow::Borrowed(SEMANTIC_CATEGORY),
                    });
                }
            } else if memory.len() < limit {
                memory.push(hit_to_delta(hit));
            }
        }
    }

    async fn merge_semantic_seed(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        include_shared: bool,
        kept: &mut Vec<MemoryDelta<'static>>,
    ) {
        let Some(backend) = self.backend() else {
            return;
        };
        let scope = MemoryScope {
            workspace_id: workspace.clone(),
            fleet_id: fleet.clone(),
            include_shared,
        };
        let hits = match backend
            .search(&scope, SEED_QUERY, SEED_HIT_LIMIT, self.seed_timeout())
            .await
        {
            Ok(hits) => hits,
            Err(err) => {
                log_degraded("seed", &err);
                return;
            }
        };
        let mut used = window::total_bytes(kept);
        let mut existing: HashSet<String> = kept
            .iter()
            .map(|entry| entry.content.as_ref().to_owned())
            .collect();
        for hit in hits {
            if !existing.insert(hit.content.clone()) {
                continue;
            }
            let delta = hit_to_delta(hit);
            let next = used.saturating_add(delta.bytes());
            if next > LOAD_WINDOW_BYTES {
                break;
            }
            used = next;
            kept.push(delta);
        }
    }

    /// `others` as shared entries, each naming its writer; no read of the
    /// workspace's fleets when there is nothing to name.
    async fn named(
        &self,
        workspace: &Uuid7,
        others: Vec<Record>,
    ) -> Result<Vec<SharedMemory<'static>>> {
        if others.is_empty() {
            return Ok(Vec::new());
        }
        let names = self.directory().names(workspace).await?;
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

fn is_other_fleet(hit: &MemoryHit, fleet: &Uuid7) -> bool {
    hit.writer_fleet_id
        .as_deref()
        .is_some_and(|writer| writer != fleet.as_str())
}

fn hit_to_delta(hit: MemoryHit) -> MemoryDelta<'static> {
    MemoryDelta {
        key: Cow::Owned(format!("mem0:{}", hit.id)),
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
