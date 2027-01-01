//! Manifest page resolution, root verification, and workspace entry projection.

use std::collections::BTreeMap;
use std::sync::Arc;

use af_chunk_store::Resolved;
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CHECKPOINT_PAGE_BYTES, CheckpointEntry, CheckpointPage, DurableTaskFileEntry,
};
use moka::{future::Cache, policy::EvictionPolicy};
use sqlx::PgConnection;

use super::super::{page::Page, row::Plan};
use crate::{Result, durable_task::DurableTaskRefusal, error::query};

// not a limit: in-memory moka cache eviction bound; evicted checkpoints re-read from Postgres
const MANIFEST_CACHE_MAX_ENTRIES: u64 = 200_000;

/// Bounded per-replica cache of verified resolved checkpoint trees keyed by
/// immutable `(checkpoint_id, manifest_root)`. Held behind `Arc` so it adds
/// one pointer to `DurableTasks`, which rides inside async futures.
#[derive(Debug, Clone)]
pub(in crate::durable_task) struct ManifestCache {
    entries: Arc<Cache<(Uuid7, String), Arc<Resolved>>>,
}

impl Default for ManifestCache {
    fn default() -> Self {
        Self {
            entries: Arc::new(
                Cache::builder()
                    .max_capacity(MANIFEST_CACHE_MAX_ENTRIES)
                    .weigher(|_key, tree: &Arc<Resolved>| {
                        u32::try_from(tree.entries().len().max(1)).unwrap_or(u32::MAX)
                    })
                    .eviction_policy(EvictionPolicy::lru())
                    .build(),
            ),
        }
    }
}

pub(super) async fn resolve_cached(
    cache: &ManifestCache,
    connection: &mut PgConnection,
    plan: &Plan,
) -> Result<Arc<Resolved>> {
    let root = plan
        .manifest_root
        .as_deref()
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let key = (plan.id.clone(), root.to_owned());
    if let Some(tree) = cache.entries.get(&key).await {
        return Ok(tree);
    }
    let tree = Arc::new(resolve_tree(connection, plan).await?);
    cache.entries.insert(key, Arc::clone(&tree)).await;
    Ok(tree)
}

pub(super) async fn resolve_tree(connection: &mut PgConnection, plan: &Plan) -> Result<Resolved> {
    let pages = fetch_pages(connection, plan).await?;
    let mut tree = Resolved::default();
    if plan.base_id.is_some() {
        let expected = plan
            .base_manifest_root
            .as_deref()
            .filter(|_| !plan.base_page_ids.is_empty())
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        let ids: Vec<&str> = plan.base_page_ids.iter().map(Uuid7::as_str).collect();
        apply_pages(&pages, &ids, expected, true, &mut tree)?;
    }
    for link in &plan.chain {
        let ids: Vec<&str> = link.page_ids.iter().map(String::as_str).collect();
        apply_pages(&pages, &ids, &link.manifest_root, false, &mut tree)?;
    }
    let expected = plan
        .manifest_root
        .as_deref()
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let ids: Vec<&str> = plan.page_ids.iter().map(Uuid7::as_str).collect();
    apply_pages(&pages, &ids, expected, false, &mut tree)?;
    verify_symlinks(&tree)?;
    Ok(tree)
}

async fn fetch_pages(connection: &mut PgConnection, plan: &Plan) -> Result<BTreeMap<String, Page>> {
    let mut all_ids = Vec::new();
    all_ids.extend(plan.base_page_ids.iter().cloned());
    for link in &plan.chain {
        for id in &link.page_ids {
            all_ids.push(
                Uuid7::parse(id).map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?,
            );
        }
    }
    all_ids.extend(plan.page_ids.iter().cloned());
    let rows = sqlx::query_as::<_, Page>(include_str!("../sql/pages_by_ids.sql"))
        .bind(&all_ids)
        .bind(&plan.id)
        .bind(&plan.base_id)
        .fetch_all(connection)
        .await
        .map_err(query("read durable task checkpoint manifest pages"))?;
    Ok(rows
        .into_iter()
        .map(|page| (page.id.as_str().to_owned(), page))
        .collect())
}

fn verify_symlinks(tree: &Resolved) -> Result<()> {
    af_validate::checkpoint_links(tree.entries().values().filter_map(|entry| match entry {
        CheckpointEntry::Symlink { path, target } => Some((path.as_str(), target.as_str())),
        CheckpointEntry::File(_)
        | CheckpointEntry::Directory { .. }
        | CheckpointEntry::Remove { .. } => None,
    }))
    .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible.into())
}

pub(super) fn apply_pages(
    pages: &BTreeMap<String, Page>,
    ids: &[&str],
    expected_root: &str,
    forbid_history: bool,
    tree: &mut Resolved,
) -> Result<()> {
    let mut digests = Vec::with_capacity(ids.len());
    let mut previous = String::new();
    for (position, id) in ids.iter().enumerate() {
        let digest = apply_one_page(pages, id, position, forbid_history, &mut previous, tree)?;
        digests.push((*id, digest));
    }
    let root = af_crypto::checkpoint_digest::manifest_root(
        digests.iter().map(|(id, digest)| (*id, digest.as_str())),
    );
    if root != expected_root {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(())
}

fn apply_one_page(
    pages: &BTreeMap<String, Page>,
    id: &str,
    position: usize,
    forbid_history: bool,
    previous: &mut String,
    tree: &mut Resolved,
) -> Result<String> {
    let page = pages
        .get(id)
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let body = page
        .body
        .as_deref()
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let actual_digest = af_core::etag::sha256_hex(body);
    if page.digest.as_deref() != Some(actual_digest.as_str()) || body.len() > CHECKPOINT_PAGE_BYTES
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let contents: CheckpointPage = serde_json::from_slice(body)
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    garde::Validate::validate(&contents)
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    if usize::try_from(contents.page_number).ok() != Some(position)
        || usize::try_from(page.number).ok() != Some(position)
        || (forbid_history && !contents.history_objects.is_empty())
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    for entry in contents.entries {
        if !previous.is_empty() && previous.as_str() >= entry.path() {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        entry.path().clone_into(previous);
        tree.apply(entry);
    }
    Ok(actual_digest)
}

pub(super) fn entry_to_wire(entry: &CheckpointEntry) -> Option<DurableTaskFileEntry> {
    match entry {
        CheckpointEntry::File(file) => Some(DurableTaskFileEntry::File {
            path: file.path.clone(),
            size_bytes: file.size,
            executable: file.executable,
            tier: file.tier,
        }),
        CheckpointEntry::Directory { path } => {
            Some(DurableTaskFileEntry::Directory { path: path.clone() })
        }
        CheckpointEntry::Symlink { path, target } => Some(DurableTaskFileEntry::Symlink {
            path: path.clone(),
            target: target.clone(),
        }),
        CheckpointEntry::Remove { .. } => None,
    }
}
