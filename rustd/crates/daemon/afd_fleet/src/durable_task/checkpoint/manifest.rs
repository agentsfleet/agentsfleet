//! Proves the pages a commit names are the ones stored: each page's digest and
//! order, the manifest root, the history chain and every referenced object.

use super::{page::Page, row::Plan};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal,
        row::{counter, small_counter},
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointCommitInput, CheckpointMode, CheckpointPage};
use futures_util::TryStreamExt as _;
use sqlx::PgConnection;

struct Manifest {
    pages: Vec<(String, String)>,
    history: Vec<Uuid7>,
}

#[derive(sqlx::FromRow)]
struct History {
    id: Uuid7,
    plaintext_digest: String,
    plaintext_size: i64,
}

pub(super) async fn verify_manifest(
    connection: &mut PgConnection,
    plan: &Plan,
    input: &CheckpointCommitInput,
    max_tree_entries: usize,
    max_history_bytes: i64,
) -> Result<()> {
    let manifest = scan(connection, plan, max_tree_entries).await?;
    if af_crypto::checkpoint_digest::manifest_root(
        manifest
            .pages
            .iter()
            .map(|(id, digest)| (id.as_str(), digest.as_str())),
    ) != input.manifest_root
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let history = history(connection, plan, &manifest.history, max_history_bytes).await?;
    if history != input.history_digest {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let base = plan.mode()? == CheckpointMode::RetainBase;
    let complete: bool = sqlx::query_scalar(include_str!("sql/objects_complete.sql"))
        .bind((!base).then_some(&plan.id))
        .bind(plan.base_id.as_ref().filter(|_| base))
        .bind(&plan.workspace_id)
        .fetch_one(&mut *connection)
        .await
        .map_err(query(
            "prove every referenced object verified and not tombstoned",
        ))?;
    if !complete {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(())
}

async fn scan(
    connection: &mut PgConnection,
    plan: &Plan,
    max_tree_entries: usize,
) -> Result<Manifest> {
    let mut tree = super::effective::Tree::with_max_entries(max_tree_entries);
    let mut manifest_bytes = 0;
    if plan.mode()? == CheckpointMode::Incremental && plan.base_id.is_some() {
        let base = scan_pages(
            connection,
            plan,
            true,
            &plan.base_page_ids,
            &mut tree,
            &mut manifest_bytes,
        )
        .await?;
        if Some(af_crypto::checkpoint_digest::manifest_root(
            base.pages
                .iter()
                .map(|(id, digest)| (id.as_str(), digest.as_str())),
        )) != plan.base_manifest_root
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
    }
    if plan.parent_id.is_some() {
        super::chain::pages(connection, &plan.id, |page| tree.ancestor(page)).await?;
    }
    let manifest = scan_pages(
        connection,
        plan,
        plan.mode()? == CheckpointMode::RetainBase,
        &plan.page_ids,
        &mut tree,
        &mut manifest_bytes,
    )
    .await?;
    tree.verify(
        small_counter(plan.entry_count, "checkpoint entry_count")?,
        counter(plan.logical_bytes, "checkpoint logical_bytes")?,
    )?;
    Ok(manifest)
}

async fn scan_pages(
    connection: &mut PgConnection,
    plan: &Plan,
    base: bool,
    ids: &[Uuid7],
    tree: &mut super::effective::Tree,
    manifest_bytes: &mut usize,
) -> Result<Manifest> {
    let mut rows = sqlx::query_as::<_, Page>(include_str!("sql/pages_complete.sql"))
        .bind((!base).then_some(&plan.id))
        .bind(plan.base_id.as_ref().filter(|_| base))
        .fetch(connection);
    let mut manifest = Manifest {
        pages: Vec::with_capacity(ids.len()),
        history: Vec::new(),
    };
    let mut last_path: Option<String> = None;
    while let Some(page) = rows
        .try_next()
        .await
        .map_err(query("stream ordered complete manifest pages"))?
    {
        let position = manifest.pages.len();
        if ids.get(position) != Some(&page.id)
            || usize::try_from(page.number).ok() != Some(position)
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let bytes = page
            .body
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        *manifest_bytes = manifest_bytes
            .checked_add(bytes.len())
            .ok_or(DurableTaskRefusal::LimitExhausted)?;
        let digest = page
            .digest
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        if af_core::etag::sha256_hex(&bytes) != digest {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let contents: CheckpointPage =
            serde_json::from_slice(&bytes).map_err(af_core::json::Unreadable::from)?;
        for entry in contents.entries {
            if last_path
                .as_deref()
                .is_some_and(|last| last >= entry.path())
            {
                return Err(DurableTaskRefusal::CheckpointIncompatible.into());
            }
            last_path = Some(entry.path().to_owned());
            tree.apply(entry)?;
        }
        manifest.pages.push((page.id.into(), digest));
        let history = contents
            .history_objects
            .iter()
            .map(|object| Uuid7::parse(object))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_text| DurableTaskRefusal::CheckpointIncompatible)?;
        manifest.history.extend(history);
    }
    if manifest.pages.len() != ids.len() {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(manifest)
}

async fn history(
    connection: &mut PgConnection,
    plan: &Plan,
    ids: &[Uuid7],
    max_history_bytes: i64,
) -> Result<String> {
    let rows: Vec<History> = sqlx::query_as(include_str!("sql/history.sql"))
        .bind(ids)
        .bind(&plan.workspace_id)
        .fetch_all(connection)
        .await
        .map_err(query("verify exact ordered history chunk identities"))?;
    if rows.len() != ids.len() {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let bytes = rows
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.plaintext_size))
        .ok_or(DurableTaskRefusal::LimitExhausted)?;
    if bytes > max_history_bytes {
        return Err(DurableTaskRefusal::LimitExhausted.into());
    }
    // `plaintext_size` is `CHECK (plaintext_size > 0)`, so it is its own magnitude.
    let chunks = rows.iter().map(|row| {
        (
            row.id.as_str(),
            row.plaintext_digest.as_str(),
            row.plaintext_size.unsigned_abs(),
        )
    });
    Ok(af_crypto::checkpoint_digest::history_root(chunks))
}
