//! Filter and keyset mechanics for runner history reads.

use af_core::id::Uuid7;
use af_core::spelling::to_spelling;
use afd_api_wire::admin::{RunnerEventItem, RunnerEventType};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use crate::error::Result;
use crate::sql;

use super::KeysetCursor;
use super::page_row::PageTurnRow;

/// The statement an event page runs: its rows decode by name.
type HistoryPage<'a> =
    sqlx::query::QueryAs<'a, sqlx::Postgres, PageTurnRow, sqlx::postgres::PgArguments>;

/// Validated filters over one runner's append-only history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunnerHistoryFilter {
    /// The stored spellings of the types asked for, as the column holds them.
    event_types: Vec<String>,
    since: Option<Timestamp>,
    until: Option<Timestamp>,
}

impl RunnerHistoryFilter {
    /// Builds a filter when the inclusive time window is ordered and every
    /// type asked for has a stored spelling.
    ///
    /// The spelling is the type's own serde declaration, the one the column was
    /// written with. A type without one refuses the filter rather than dropping
    /// out of it: a dropped type would widen the read to every type.
    #[must_use]
    pub fn new(
        event_types: Vec<RunnerEventType>,
        since: Option<Timestamp>,
        until: Option<Timestamp>,
    ) -> Option<Self> {
        if matches!((since, until), (Some(start), Some(end)) if end < start) {
            return None;
        }
        let event_types = event_types
            .into_iter()
            .map(|event_type| to_spelling(&event_type))
            .collect::<Option<Vec<String>>>()?;
        Some(Self {
            event_types,
            since,
            until,
        })
    }

    pub(super) fn event_type_names(&self) -> Option<Vec<String>> {
        (!self.event_types.is_empty()).then(|| self.event_types.clone())
    }

    pub(super) const fn since(&self) -> Option<Timestamp> {
        self.since
    }

    pub(super) const fn until(&self) -> Option<Timestamp> {
        self.until
    }
}

pub(super) fn statement<'a>(
    runner: &'a Uuid7,
    filter: &RunnerHistoryFilter,
    event_types: Option<Vec<String>>,
    cursor: Option<&'a KeysetCursor>,
    limit: u32,
    tenant: Option<&'a Uuid7>,
    platform: bool,
) -> HistoryPage<'a> {
    let since = filter.since().map(Timestamp::to_sqlx);
    let until = filter.until().map(Timestamp::to_sqlx);
    match cursor {
        None => sqlx::query_as(sql::runner_view::LIST_EVENTS_FIRST)
            .bind(runner)
            .bind(event_types)
            .bind(since)
            .bind(until)
            .bind(super::store::past_page(limit))
            .bind(sql::event_type::RUN_ACQUIRED)
            .bind(sql::event_type::RUN_RELEASED)
            .bind(tenant)
            .bind(platform),
        Some(boundary) => sqlx::query_as(sql::runner_view::LIST_EVENTS_AFTER)
            .bind(runner)
            .bind(event_types)
            .bind(since)
            .bind(until)
            .bind(boundary.created_at().to_sqlx())
            .bind(boundary.id())
            .bind(super::store::past_page(limit))
            .bind(sql::event_type::RUN_ACQUIRED)
            .bind(sql::event_type::RUN_RELEASED)
            .bind(boundary.event_type())
            .bind(tenant)
            .bind(platform),
    }
}

pub(super) fn cursor(
    items: &[RunnerEventItem<'static>],
    more: bool,
) -> Result<Option<KeysetCursor>> {
    if !more {
        return Ok(None);
    }
    items
        .last()
        .map(|item| {
            let id = Uuid7::parse(&item.id)
                .map_err(crate::error::row_malformed("runner.history", "id"))?;
            Ok(match to_spelling(&item.event_type) {
                Some(event_type) => KeysetCursor::for_event(item.occurred_at, id, event_type),
                None => KeysetCursor::new(item.occurred_at, id),
            })
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_filter_accepts_open_bounds_and_refuses_a_reversed_window() {
        let start = Timestamp::constant(10, 0);
        let later = Timestamp::constant(11, 0);
        assert!(RunnerHistoryFilter::new(Vec::new(), None, None).is_some());
        assert!(RunnerHistoryFilter::new(Vec::new(), Some(start), None).is_some());
        assert!(RunnerHistoryFilter::new(Vec::new(), None, Some(start)).is_some());
        assert!(RunnerHistoryFilter::new(Vec::new(), Some(start), Some(start)).is_some());
        assert!(RunnerHistoryFilter::new(Vec::new(), Some(later), Some(start)).is_none());
    }

    #[test]
    fn event_filter_binds_each_type_by_the_spelling_the_column_stores() {
        let filter = RunnerHistoryFilter::new(
            vec![
                RunnerEventType::RunnerTokenRotated,
                RunnerEventType::RunAcquired,
            ],
            None,
            None,
        );
        // pin test: literal is the contract
        assert_eq!(
            filter.and_then(|filter| filter.event_type_names()),
            Some(vec![
                "runner_token_rotated".to_owned(),
                "run_acquired".to_owned()
            ])
        );
        let unfiltered = RunnerHistoryFilter::new(Vec::new(), None, None);
        assert_eq!(
            unfiltered.and_then(|filter| filter.event_type_names()),
            None
        );
    }
}
