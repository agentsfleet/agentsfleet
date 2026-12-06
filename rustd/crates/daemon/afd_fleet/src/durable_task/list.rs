//! Current work uses the unfinished-task index and excludes private evidence.

use af_core::id::Uuid7;
use jiff_sqlx::ToSqlx as _;

use super::{
    DurableTaskAfter, DurableTaskPage, DurableTaskScope, DurableTaskSummary, DurableTasks, fetch,
    row,
};
use crate::error::Result;

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Option<Uuid7>,
    title: Option<String>,
    state: Option<String>,
    resource_version: Option<i64>,
    generation: Option<i64>,
    created_at: Option<jiff_sqlx::Timestamp>,
    expires_at: Option<jiff_sqlx::Timestamp>,
}

impl SummaryRow {
    fn into_summary(self) -> Result<Option<DurableTaskSummary>> {
        let Some(id) = self.id else {
            return Ok(None);
        };
        let Some(title) = self.title else {
            return Ok(None);
        };
        let Some(state) = self.state else {
            return Ok(None);
        };
        let Some(resource_version) = self.resource_version else {
            return Ok(None);
        };
        let Some(generation) = self.generation else {
            return Ok(None);
        };
        let Some(created_at) = self.created_at else {
            return Ok(None);
        };
        let Some(expires_at) = self.expires_at else {
            return Ok(None);
        };
        Ok(Some(DurableTaskSummary {
            id: id.into(),
            title,
            state: row::state(&state)?,
            resource_version: row::counter(resource_version, "resource_version")?,
            generation: row::counter(generation, "generation")?,
            created_at: created_at.to_jiff(),
            expires_at: expires_at.to_jiff(),
        }))
    }
}

pub(super) async fn read(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    after: Option<&DurableTaskAfter>,
    limit: u32,
) -> Result<DurableTaskPage> {
    let limit = limit.max(1);
    let statement = sqlx::query_as(include_str!("sql/list.sql"))
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .bind(after.map(|boundary| boundary.created_at.to_sqlx()))
        .bind(after.map(|boundary| &boundary.id))
        .bind(i64::from(limit) + 1);
    let rows: Vec<SummaryRow> =
        fetch::rows(tasks.runs.pool(), statement, "list current durable tasks").await?;
    if rows.is_empty() {
        return Err(super::DurableTaskRefusal::NotFound.into());
    }
    let mut items: Vec<DurableTaskSummary> = rows
        .into_iter()
        .filter_map(|stored| stored.into_summary().transpose())
        .collect::<Result<_>>()?;
    // A `u32` always fits the `usize` of every target this daemon builds for.
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = items.len() > limit;
    items.truncate(limit);
    Ok(DurableTaskPage { items, more })
}
