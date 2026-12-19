use af_core::id::Uuid7;
use jiff_sqlx::ToSqlx as _;

use super::decode::{DetailRow, ItemRow, TurnRow};
use super::page_row::PageItemRow;
use super::{
    KeysetCursor, RunnerDetail, RunnerHistoryFilter, RunnerHistoryPage, RunnerItem, RunnerPage,
    history,
};
use crate::error::{Result, query, runner_not_found};
use crate::scope::RunnerScope;
use crate::sql;

const CONTEXT_RUNNER_LIST: &str = "runner list page";
const CONTEXT_RUNNER_DETAIL: &str = "runner detail";
const CONTEXT_EVENT_LIST: &str = "runner event page";

impl RunnerScope<'_> {
    /// Lists one runner's append-only history newest first in one autocommit
    /// statement (owner existence, filtered total, and page share one MVCC
    /// snapshot).
    ///
    /// # Errors
    /// Reports a missing runner, datastore failures, or malformed history rows.
    pub async fn runner_history(
        &self,
        runner: &Uuid7,
        filter: &RunnerHistoryFilter,
        cursor: Option<&KeysetCursor>,
        limit: u32,
    ) -> Result<RunnerHistoryPage> {
        let mut connection = self.runners.pool().acquire().await?;
        let event_types = filter.event_type_names();
        let page_rows = history::statement(
            runner,
            filter,
            event_types,
            cursor,
            limit,
            self.owner.tenant(),
            self.owner.platform(),
        )
        .fetch_all(&mut *connection)
        .await
        .map_err(query(CONTEXT_EVENT_LIST))?;
        let Some(first) = page_rows.first() else {
            return Err(runner_not_found());
        };
        let total = first.total;
        let mut rows: Vec<TurnRow> = page_rows
            .into_iter()
            .filter_map(|row| row.into_turn().transpose())
            .collect::<Result<Vec<_>>>()?;
        let more = trim_to_page(&mut rows, limit);
        let items = rows
            .into_iter()
            .map(TurnRow::parse)
            .collect::<Result<Vec<_>>>()?;
        Ok(RunnerHistoryPage {
            next_cursor: history::cursor(&items, more)?,
            items,
            total,
        })
    }

    /// Lists runners newest first, deriving liveness at the database's clock.
    /// The total and the page read one statement's MVCC snapshot, so a runner
    /// registered concurrently is in both or in neither.
    ///
    /// # Errors
    /// Reports datastore failures or malformed stored rows.
    pub async fn list_runners(
        &self,
        cursor: Option<&KeysetCursor>,
        limit: u32,
    ) -> Result<RunnerPage> {
        let mut connection = self.runners.pool().acquire().await?;
        let statement = cursor.map_or_else(
            || {
                sqlx::query_as::<_, PageItemRow>(sql::runner_view::LIST_RUNNERS_FIRST)
                    .bind(sql::RUN_STATUS_ACTIVE)
                    .bind(past_page(limit))
                    .bind(self.owner.tenant())
            },
            |boundary| {
                sqlx::query_as::<_, PageItemRow>(sql::runner_view::LIST_RUNNERS_AFTER)
                    .bind(sql::RUN_STATUS_ACTIVE)
                    .bind(boundary.created_at().to_sqlx())
                    .bind(boundary.id())
                    .bind(past_page(limit))
                    .bind(self.owner.tenant())
            },
        );
        let page_rows = statement
            .bind(self.owner.platform())
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_RUNNER_LIST))?;
        let total = page_rows.first().map_or(0, |row| row.total);
        let mut rows: Vec<ItemRow> = page_rows
            .into_iter()
            .filter_map(|row| row.into_item().transpose())
            .collect::<Result<Vec<_>>>()?;
        let more = trim_to_page(&mut rows, limit);
        let items = rows
            .into_iter()
            .map(|row| row.parse(self.runners.clock()))
            .collect::<Result<Vec<_>>>()?;
        Ok(RunnerPage {
            next_cursor: page_cursor(&items, more),
            items,
            total,
        })
    }

    /// Reads one runner with its current work summary.
    ///
    /// # Errors
    /// Reports a missing runner, datastore failures, or malformed stored rows.
    pub async fn runner_detail(&self, runner: &Uuid7) -> Result<RunnerDetail> {
        let mut connection = self.runners.pool().acquire().await?;
        sqlx::query_as::<_, DetailRow>(sql::runner_view::RUNNER_DETAIL)
            .bind(runner)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(self.owner.tenant())
            .bind(self.owner.platform())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_RUNNER_DETAIL))?
            .ok_or_else(runner_not_found)?
            .parse(self.runners.clock())
    }
}

/// The row count a page reads: one past `limit`, so the extra row can prove
/// that another page follows. A full page alone does not prove it, because the
/// stream may end exactly on it.
pub(super) fn past_page(limit: u32) -> i64 {
    i64::from(limit) + 1
}

/// Cuts `rows` back to `limit` and answers whether a row lay past it.
fn trim_to_page<T>(rows: &mut Vec<T>, limit: u32) -> bool {
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > page;
    rows.truncate(page);
    more
}

fn page_cursor(items: &[RunnerItem], more: bool) -> Option<KeysetCursor> {
    more.then(|| items.last())
        .flatten()
        .map(|item| KeysetCursor::new(item.created_at, item.id.clone()))
}
