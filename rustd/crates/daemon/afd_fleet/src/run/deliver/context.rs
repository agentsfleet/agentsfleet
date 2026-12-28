//! Folded single-query reader for assignment context.
//!
//! Reads chat compaction, Page 1 of finished conversation history and its
//! batched tool calls, the fleet's memory window (when sharing the run pool),
//! pending settled `share`-mode subagent overlays, (for resumed judged
//! continuations only) the originating turn, and (for judged non-task runs)
//! unfinished durable tasks in one read-only `UNION ALL` statement over a
//! single MVCC snapshot.

use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskEffectState, DurableTaskInputCandidate};
use af_wire::memory::Visibility;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::turn::TurnKind;
use afd_memory::{Record, WindowEntry};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::Value;
use sqlx::PgConnection;

use crate::durable_task::inputs::{Candidate, decode_candidate};
use crate::error::{Result, query};
use crate::run::history::{CallRow, FINISHED, FinishedTurn};
use crate::run::origin::OriginTurn;
use crate::subagent::MAX_SHARE_OVERLAYS;

const CONTEXT_ASSIGNMENT: &str = "load assignment context";
const ASSIGNMENT_CONTEXT: &str = include_str!("sql/assignment_context.sql");

const ROW_KIND_COMPACTION: &str = "compaction";
const ROW_KIND_HISTORY_TURN: &str = "history_turn";
const ROW_KIND_HISTORY_CALL: &str = "history_call";
const ROW_KIND_MEMORY: &str = "memory";
const ROW_KIND_SHARE_OVERLAY: &str = "share_overlay";
const ROW_KIND_ORIGIN_TURN: &str = "origin_turn";
const ROW_KIND_UNFINISHED_TASK: &str = "unfinished_task";

/// Whether the folded query reads `loops.compactions` and, if so, which identity
/// authorizes applying `covered_through` as the history watermark.
pub(super) enum CompactionQuery<'a> {
    Skip,
    Load(Option<&'a af_context::Identity>),
}

/// Inputs to [`fetch_on`] controlling which context branches run.
pub(super) struct FoldedContextParams<'a> {
    pub(super) workspace_id: &'a Uuid7,
    pub(super) fleet_id: &'a Uuid7,
    pub(super) lane_id: &'a Uuid7,
    pub(super) turn_id: &'a Uuid7,
    pub(super) cursor_created_at: Timestamp,
    pub(super) compaction: CompactionQuery<'a>,
    pub(super) history_page_turns: Option<i64>,
    pub(super) memory_reads_workspace: Option<bool>,
    pub(super) include_origin: bool,
    pub(super) include_unfinished_tasks: bool,
}

/// Decoded rows from one [`fetch_on`] execution, ready for validation and assembly.
#[derive(Default)]
pub(super) struct FoldedContext {
    pub(super) compaction_document: Option<Value>,
    pub(super) compaction_watermark: Option<i64>,
    pub(super) history_turns: Vec<FinishedTurn>,
    pub(super) history_calls: Vec<CallRow>,
    pub(super) memory_entries: Vec<WindowEntry>,
    pub(super) share_overlays: Vec<String>,
    pub(super) origin_turn: Option<OriginTurn>,
    pub(super) unfinished_tasks: Vec<DurableTaskInputCandidate>,
}

#[derive(sqlx::FromRow)]
pub(super) struct AssignmentContextRow {
    row_kind: String,
    compaction_document: Option<Value>,
    compaction_watermark: Option<i64>,
    turn_id: Option<Uuid7>,
    created_at: Option<jiff_sqlx::Timestamp>,
    updated_at: Option<jiff_sqlx::Timestamp>,
    sequence: Option<i64>,
    fencing_token: Option<i64>,
    actor: Option<String>,
    kind: Option<String>,
    status: Option<String>,
    failure_reason: Option<String>,
    request_json: Option<String>,
    answer_text: Option<String>,
    durable_task_id: Option<Uuid7>,
    task_title: Option<String>,
    tool: Option<String>,
    arguments: Option<String>,
    output: Option<String>,
    memory_fleet_id: Option<Uuid7>,
    writer_fleet_name: Option<String>,
    memory_key: Option<String>,
    memory_content: Option<String>,
    memory_category: Option<String>,
    workspace_visible: Option<bool>,
    share_overlay_json: Option<String>,
    producer: Option<String>,
    slack_person_allowed: Option<bool>,
    task_target: Option<String>,
    task_wait_checks: Option<String>,
    task_last_commit: Option<String>,
}

/// Executes the folded assignment-context statement in one round-trip on the
/// caller's connection. Separated from [`decode_rows`] so SQL errors isolate
/// per-branch fallbacks while malformed fail-closed `unfinished_task` rows
/// propagate immediately.
pub(super) async fn fetch_on(
    connection: &mut PgConnection,
    params: &FoldedContextParams<'_>,
) -> Result<Vec<AssignmentContextRow>> {
    let max_frame_bytes = i64::try_from(MESSAGE_BYTES_MAX).unwrap_or(i64::MAX);
    let (include_compaction, expected_identity) = match params.compaction {
        CompactionQuery::Skip => (false, None),
        CompactionQuery::Load(identity) => (true, identity),
    };
    sqlx::query_as(ASSIGNMENT_CONTEXT)
        .bind(params.workspace_id)
        .bind(params.fleet_id)
        .bind(params.lane_id)
        .bind(params.turn_id)
        .bind(params.cursor_created_at.to_sqlx())
        .bind(include_compaction)
        .bind(expected_identity.map(|id| id.scope.as_str()))
        .bind(expected_identity.map(|id| id.model.as_str()))
        .bind(expected_identity.map(|id| id.pinned.as_str()))
        .bind(params.history_page_turns.is_some())
        .bind(FINISHED.as_slice())
        .bind(params.history_page_turns.unwrap_or(0))
        .bind(max_frame_bytes)
        .bind(params.memory_reads_workspace.is_some())
        .bind(params.memory_reads_workspace.unwrap_or(false))
        .bind(TurnKind::SubagentMsg.as_str())
        .bind(MAX_SHARE_OVERLAYS)
        .bind(params.include_origin)
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(ROW_KIND_COMPACTION)
        .bind(ROW_KIND_HISTORY_TURN)
        .bind(ROW_KIND_HISTORY_CALL)
        .bind(ROW_KIND_MEMORY)
        .bind(ROW_KIND_SHARE_OVERLAY)
        .bind(ROW_KIND_ORIGIN_TURN)
        .bind(params.include_unfinished_tasks)
        .bind(DurableTaskEffectState::Confirmed.as_str())
        .bind(ROW_KIND_UNFINISHED_TASK)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT_ASSIGNMENT))
}

/// Decodes raw folded rows, failing closed if any `unfinished_task` row is
/// malformed or missing required columns.
pub(super) fn decode_rows(rows: Vec<AssignmentContextRow>) -> Result<FoldedContext> {
    let mut folded = FoldedContext::default();
    for row in rows {
        match row.row_kind.as_str() {
            ROW_KIND_COMPACTION => {
                folded.compaction_document = row.compaction_document;
                folded.compaction_watermark = row.compaction_watermark;
            }
            ROW_KIND_HISTORY_TURN => decode_history_turn(row, &mut folded.history_turns),
            ROW_KIND_HISTORY_CALL => decode_history_call(row, &mut folded.history_calls),
            ROW_KIND_MEMORY => decode_memory_entry(row, &mut folded.memory_entries),
            ROW_KIND_SHARE_OVERLAY => {
                if let Some(raw) = row.share_overlay_json {
                    folded.share_overlays.push(raw);
                }
            }
            ROW_KIND_ORIGIN_TURN => {
                if let (
                    Some(id),
                    Some(actor),
                    Some(producer),
                    Some(request_json),
                    Some(slack_person_allowed),
                ) = (
                    row.turn_id,
                    row.actor,
                    row.producer,
                    row.request_json,
                    row.slack_person_allowed,
                ) {
                    folded.origin_turn = Some(OriginTurn {
                        id,
                        actor,
                        producer,
                        request_json,
                        slack_person_allowed,
                    });
                }
            }
            ROW_KIND_UNFINISHED_TASK => {
                decode_unfinished_task(row, &mut folded.unfinished_tasks)?;
            }
            _ => {}
        }
    }
    Ok(folded)
}

fn decode_unfinished_task(
    row: AssignmentContextRow,
    out: &mut Vec<DurableTaskInputCandidate>,
) -> Result<()> {
    let (Some(id), Some(title), Some(state), Some(generation), Some(target)) = (
        row.durable_task_id,
        row.task_title,
        row.status,
        row.sequence,
        row.task_target,
    ) else {
        return Err(query(CONTEXT_ASSIGNMENT)(sqlx::Error::Decode(
            "unfinished_task row missing required column".into(),
        )));
    };
    let candidate = Candidate {
        id,
        title,
        state,
        generation,
        target,
        wait_checks: row.task_wait_checks,
        last_commit: row.task_last_commit,
        last_answer: row.answer_text,
    };
    out.push(decode_candidate(candidate)?);
    Ok(())
}

fn decode_history_turn(row: AssignmentContextRow, out: &mut Vec<FinishedTurn>) {
    if let (
        Some(turn_id),
        Some(created_at),
        Some(sequence),
        Some(actor),
        Some(kind),
        Some(status),
        Some(request_json),
    ) = (
        row.turn_id,
        row.created_at,
        row.sequence,
        row.actor,
        row.kind,
        row.status,
        row.request_json,
    ) {
        out.push(FinishedTurn {
            turn_id,
            created_at: created_at.to_jiff(),
            sequence,
            actor,
            kind,
            status,
            failure_reason: row.failure_reason,
            request_json,
            answer_text: row.answer_text,
            durable_task_id: row.durable_task_id,
            task_title: row.task_title,
        });
    }
}

fn decode_history_call(row: AssignmentContextRow, out: &mut Vec<CallRow>) {
    if let (
        Some(turn_id),
        Some(fencing_token),
        Some(sequence),
        Some(tool),
        Some(status),
        Some(arguments),
        Some(output),
    ) = (
        row.turn_id,
        row.fencing_token,
        row.sequence,
        row.tool,
        row.status,
        row.arguments,
        row.output,
    ) {
        out.push(CallRow {
            turn_id,
            fencing_token,
            sequence,
            tool,
            status,
            arguments,
            output,
        });
    }
}

fn decode_memory_entry(row: AssignmentContextRow, out: &mut Vec<WindowEntry>) {
    if let (
        Some(fleet),
        Some(key),
        Some(content),
        Some(category),
        Some(workspace_visible),
        Some(created_at),
        Some(updated_at),
    ) = (
        row.memory_fleet_id,
        row.memory_key,
        row.memory_content,
        row.memory_category,
        row.workspace_visible,
        row.created_at,
        row.updated_at,
    ) {
        out.push(WindowEntry {
            writer_fleet_name: row.writer_fleet_name.unwrap_or_default(),
            record: Record {
                fleet,
                key,
                content,
                category,
                visibility: if workspace_visible {
                    Visibility::Workspace
                } else {
                    Visibility::Fleet
                },
                created_at: created_at.to_jiff(),
                updated_at: updated_at.to_jiff(),
            },
        });
    }
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
