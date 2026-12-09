//! The single statement behind the tool-call record verb (`M265_002` T3). Split
//! from [`super`] at the length cap: that file decides what is admissible, this
//! one proves the run and writes it in one autocommit round trip.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_wire::tool_trace::FileChange;
use jiff::Timestamp;
use serde_json::Value;

use super::{Admissible, Kept, named_turns, serving};
use crate::error::{Result, query};
use crate::run::sql;
use crate::run::sql::tool_detail as statement;
use crate::run::standing::LiveRun;
use crate::run::store::Runs;

/// Statement name, for the context a query failure carries.
const CONTEXT_KEEP: &str = "tool detail keep";

/// One row from [`statement::UPSERT_RECORDS`].
#[derive(sqlx::FromRow)]
struct KeptRow {
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    turn_id: Uuid7,
    fence: i64,
    live_seq: i64,
    actor: String,
    authorized: bool,
    served_turns: Vec<Uuid7>,
}

impl KeptRow {
    fn into_live_run(self) -> (LiveRun, bool, Vec<Uuid7>) {
        (
            LiveRun {
                lane_id: self.fleet_id.clone(),
                tenant_id: self.workspace_id.clone(),
                model: String::new(),
                fleet_id: self.fleet_id,
                workspace_id: self.workspace_id,
                turn_id: self.turn_id,
                fence: self.fence,
                live_seq: self.live_seq,
                actor: self.actor,
            },
            self.authorized,
            self.served_turns,
        )
    }
}

impl Runs {
    /// One post, in one autocommit statement: lock the run, judge its deadline
    /// and fence, take a locking read on served turns, and upsert kept records.
    pub(super) async fn keep_records(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
        presented: u64,
        candidates: BTreeMap<u64, Admissible<'_>>,
        now: Timestamp,
    ) -> Result<Kept> {
        let named = named_turns(&candidates);
        let mut columns = Columns::default();
        for Admissible { record, .. } in candidates.values() {
            columns.ids.push(self.entropy().uuid7(now)?);
            columns
                .numbers
                .push(i64::try_from(record.call_number).unwrap_or(i64::MAX));
            columns.arguments.push(
                serde_json::to_string(&record.arguments)
                    .unwrap_or_else(|_| Value::Object(record.arguments.clone()).to_string()),
            );
            columns.truncated_arguments.push(record.truncated_arguments);
            columns.outputs.push(record.output.as_ref().to_owned());
            columns
                .line_counts
                .push(i64::try_from(record.output_line_count).unwrap_or(i64::MAX));
            columns.truncated.push(record.truncated);
            columns.turns.push(Uuid7::parse(&record.turn_id)?);
            columns.kinds.push(record.kind.as_str());
            columns.tools.push(record.tool.as_ref().to_owned());
            columns.statuses.push(record.status.as_str());
            columns.sources.push(
                (!record.sources.is_empty())
                    .then(|| serde_json::to_string(&record.sources).ok())
                    .flatten(),
            );
            columns.changes.push(changes_text(&record.changes));
        }
        let mut connection = self.pool().acquire().await?;
        let row: Option<KeptRow> = sqlx::query_as(statement::UPSERT_RECORDS)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(i64::try_from(presented).ok())
            .bind(columns.ids)
            .bind(columns.numbers)
            .bind(columns.arguments)
            .bind(columns.truncated_arguments)
            .bind(columns.outputs)
            .bind(columns.line_counts)
            .bind(columns.truncated)
            .bind(columns.turns)
            .bind(columns.kinds)
            .bind(columns.tools)
            .bind(columns.statuses)
            .bind(columns.changes)
            .bind(columns.sources)
            .bind(&named)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_KEEP))?;
        let Some(row) = row else {
            return Ok(Kept::NoRun);
        };
        let (target, authorized, served_turns) = row.into_live_run();
        if !authorized {
            return Ok(Kept::Fenced(target));
        }
        let served: BTreeSet<Uuid7> = served_turns.into_iter().collect();
        let (kept, unserved) = serving(candidates, &served);
        Ok(Kept::Stored {
            target,
            stored: kept.len(),
            unserved,
        })
    }
}

/// An edit's changes as the `changes` column holds them, the wire's own
/// spelling; none for a record that changed nothing.
fn changes_text(changes: &[FileChange<'_>]) -> Option<String> {
    (!changes.is_empty())
        .then(|| serde_json::to_string(changes).ok())
        .flatten()
}

/// The upsert's arrays, one per column, filled in step.
#[derive(Debug, Default)]
struct Columns {
    ids: Vec<Uuid7>,
    numbers: Vec<i64>,
    arguments: Vec<String>,
    truncated_arguments: Vec<bool>,
    outputs: Vec<String>,
    line_counts: Vec<i64>,
    truncated: Vec<bool>,
    turns: Vec<Uuid7>,
    kinds: Vec<&'static str>,
    tools: Vec<String>,
    statuses: Vec<&'static str>,
    changes: Vec<Option<String>>,
    sources: Vec<Option<String>>,
}

#[cfg(test)]
mod changes_text_tests {
    use af_wire::tool_trace::FileChange;

    use super::changes_text;

    #[test]
    fn an_edits_changes_are_stored_as_the_wire_spells_them() {
        let changes = [
            FileChange {
                path: "src/a.rs".into(),
                added: 24,
                removed: 8,
            },
            FileChange {
                path: "docs/\"naïve\".md".into(),
                added: 0,
                removed: 1,
            },
        ];
        assert_eq!(
            changes_text(&changes),
            serde_json::to_string(&changes).ok(),
            "the column reads back as the wire's own list"
        );
    }

    #[test]
    fn a_record_that_changed_nothing_stores_no_changes() {
        assert_eq!(changes_text(&[]), None);
    }
}
