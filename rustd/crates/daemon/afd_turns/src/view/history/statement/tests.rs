//! The read texts carry one column list, and the plan suite plans every text
//! `History` picks between.
//!
//! What each text returns and how Postgres plans it are graded live, in
//! `tests/test_integration_list_plans/mod.rs`; this keeps the files in step with
//! each other and that suite's list complete.

use super::*;

/// The fourteen columns every read selects, in decode order, as each file
/// spells them. Written out here rather than read from one of the files, so a
/// file edited on its own disagrees with this and fails.
const ROW_COLUMNS: &str = "\
SELECT t.fleet_id, t.id AS turn_id, t.workspace_id,
       t.actor, t.kind AS event_type, t.status, t.token_count, t.wall_ms,
       t.failure_reason, t.failure_detail, t.effort_fallback, t.resumes_turn_id,
       t.created_at, t.updated_at,
       (SELECT SUM(charge.charged_nanos)::bigint
          FROM billing.usage_events charge
         WHERE charge.turn_id = t.id
           AND charge.fleet_id = t.fleet_id) AS cost_nanos,
       t.durable_task_id,
       (SELECT dt.title FROM fleet.tasks dt
         WHERE dt.id = t.durable_task_id) AS durable_task_title";

/// The bodies the detail and thread reads append after the row.
const BODY_COLUMNS: &str = ",
       t.request_json::text AS request_json, t.answer_text AS response_text, t.tool_calls::text AS tool_calls, t.durable_task_activity";

/// The `FROM (` boundary that follows the body columns on non-CTE thread reads.
const THREAD_BODY_END: &str = "\nFROM (";

/// The row column list on batched-CTE thread page reads (`SELECT_THREAD_PAGE`
/// and `SELECT_THREAD_PAGE_AFTER`), matching [`ROW_COLUMNS`] column for column.
const THREAD_PAGE_ROW_COLUMNS: &str = "\
SELECT t.fleet_id, t.id AS turn_id, t.workspace_id,
       t.actor, t.kind AS event_type, t.status, t.token_count, t.wall_ms,
       t.failure_reason, t.failure_detail, t.effort_fallback, t.resumes_turn_id,
       t.created_at, t.updated_at,
       (SELECT ca.costs[array_position(ca.turn_ids, t.id)] FROM cost_arrays ca) AS cost_nanos,
       t.durable_task_id,
       CASE WHEN t.durable_task_id IS NOT NULL
            THEN (SELECT ta.titles[array_position(ta.task_ids, t.durable_task_id)] FROM task_arrays ta)
       END AS durable_task_title";

/// The `FROM page t` boundary on batched-CTE thread page reads.
const THREAD_PAGE_BODY_END: &str = "\nFROM page t";

/// The continuation lookup that only single-turn `SELECT_DETAIL` appends after
/// the body columns before `FROM (`.
const DETAIL_CONTINUATION_END: &str = ",
       (SELECT sub.id FROM (
         (SELECT a.id, a.created_at FROM loops.active_turns a
           WHERE a.fleet_id = t.fleet_id AND a.resumes_turn_id = t.id
             AND a.resumes_turn_id IS NOT NULL AND a.kind = $4
           ORDER BY a.created_at ASC, a.id ASC LIMIT 1)
         UNION ALL
         (SELECT d.id, d.created_at FROM loops.done_turns d
           WHERE d.fleet_id = t.fleet_id AND d.resumes_turn_id = t.id
             AND d.resumes_turn_id IS NOT NULL AND d.kind = $4
           ORDER BY d.created_at ASC, d.id ASC LIMIT 1)
       ) sub ORDER BY sub.created_at ASC, sub.id ASC LIMIT 1) AS continued_by_turn_id
FROM (";

/// The batched-CTE thread page reads.
const THREAD_PAGES: [&str; 2] = [SELECT_THREAD_PAGE, SELECT_THREAD_PAGE_AFTER];

/// The non-CTE reads outside the listing grid.
const OTHER_THREADS: [&str; 4] = [
    SELECT_THREAD_FILTERED,
    SELECT_THREAD_FILTERED_AFTER,
    SELECT_FLEET_PAGE_OF_ACTOR,
    SELECT_FLEET_PAGE_OF_ACTOR_AFTER,
];

/// Every listing text `History::page` can pick, by `(fleet_scoped, resumes,
/// by_actor)`.
fn listings() -> Vec<&'static str> {
    [false, true]
        .into_iter()
        .flat_map(|fleet| {
            [false, true].into_iter().flat_map(move |resumes| {
                [false, true].map(|actor| listing_text(fleet, resumes, actor))
            })
        })
        .collect()
}

#[test]
fn every_read_opens_with_the_one_row_column_list() {
    for text in listings()
        .into_iter()
        .chain(OTHER_THREADS)
        .chain([SELECT_DETAIL])
    {
        assert!(
            text.trim_start_matches('(').starts_with(ROW_COLUMNS),
            "drifted:\n{text}"
        );
    }
    for text in THREAD_PAGES {
        assert!(
            text.contains(THREAD_PAGE_ROW_COLUMNS),
            "batched thread page drifted:\n{text}"
        );
    }
}

#[test]
fn every_body_read_appends_the_bodies_after_the_row() {
    for (text, row_columns, tail) in [
        (SELECT_DETAIL, ROW_COLUMNS, DETAIL_CONTINUATION_END),
        (
            SELECT_THREAD_PAGE,
            THREAD_PAGE_ROW_COLUMNS,
            THREAD_PAGE_BODY_END,
        ),
        (
            SELECT_THREAD_PAGE_AFTER,
            THREAD_PAGE_ROW_COLUMNS,
            THREAD_PAGE_BODY_END,
        ),
        (SELECT_THREAD_FILTERED, ROW_COLUMNS, THREAD_BODY_END),
        (SELECT_THREAD_FILTERED_AFTER, ROW_COLUMNS, THREAD_BODY_END),
    ] {
        let rest = text
            .split_once(row_columns)
            .and_then(|(_, after_row)| after_row.strip_prefix(BODY_COLUMNS))
            .unwrap_or_default();
        assert!(rest.starts_with(tail), "drifted:\n{text}");
    }
}

#[test]
fn every_listing_bounds_since_on_the_database_clock() {
    for text in listings() {
        assert!(
            text.contains("statement_timestamp() - $"),
            "a listing resolves its window in Rust:\n{text}"
        );
    }
}

/// The suite that plans the texts plans every one `History` runs.
#[cfg(feature = "test-util")]
#[test]
fn the_planned_texts_are_every_text_history_runs() {
    use std::collections::BTreeSet;

    let planned: BTreeSet<&str> = READ_TEXTS.iter().map(|(_, text)| *text).collect();
    let every: BTreeSet<&str> = listings()
        .into_iter()
        .chain(THREAD_PAGES)
        .chain(OTHER_THREADS)
        .collect();
    assert_eq!(planned, every);
}
