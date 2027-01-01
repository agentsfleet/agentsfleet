//! Row decoders for the folded assignment-context `UNION ALL` query.

use af_wire::durable_task::{CompletedDurableTaskSummary, DurableTaskInputCandidate};
use af_wire::memory::Visibility;
use afd_memory::{Record, WindowEntry};

use super::{AssignmentContextRow, CONTEXT_ASSIGNMENT};
use crate::durable_task::inputs::{
    Candidate, CompletedTaskRow, decode_candidate, decode_completed_task,
};
use crate::error::{Result, query};
use crate::run::history::{CallRow, FinishedTurn};

pub(super) fn decode_unfinished_task(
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
        checkpoint_available: row.checkpoint_available.unwrap_or(false),
    };
    out.push(decode_candidate(candidate)?);
    Ok(())
}

pub(super) fn decode_completed_task_row(
    row: AssignmentContextRow,
    out: &mut Vec<CompletedDurableTaskSummary>,
) {
    if let (Some(id), Some(title), Some(state)) = (row.durable_task_id, row.task_title, row.status)
        && let Ok(decoded) = decode_completed_task(CompletedTaskRow {
            id,
            title,
            state,
            last_commit: row.task_last_commit,
        })
    {
        out.push(decoded);
    }
}

pub(super) fn decode_history_turn(row: AssignmentContextRow, out: &mut Vec<FinishedTurn>) {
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

pub(super) fn decode_history_call(row: AssignmentContextRow, out: &mut Vec<CallRow>) {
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

pub(super) fn decode_memory_entry(row: AssignmentContextRow, out: &mut Vec<WindowEntry>) {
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
