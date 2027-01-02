//! Feedback for circular completion checks before a worker creates a task.

use super::Statement;
use crate::runtime::ToolErrorCode;
use af_wire::{decision::NoulCriteria, durable_task::DurableTaskStatement};
use guffbolt::ToolOutput;

pub(super) fn prepare(
    entries: Vec<Statement>,
    mask: &af_egress::TextMask,
) -> crate::Result<Vec<DurableTaskStatement>, ToolOutput> {
    entries
        .into_iter()
        .map(|entry| {
            let check = statement(entry, mask);
            if check.criteria.yes.trim() == check.criteria.no.trim() || asks_only_status(&check.question) {
                return Err(ToolOutput::failed(
                    ToolErrorCode::InvalidArguments,
                    "Describe distinct yes and no evidence for an observable result, such as file contents or a test result. The task's own status cannot prove completion.",
                ));
            }
            Ok(check)
        })
        .collect()
}

// Match only a bare question about this task. An identifier such as
// "task-finished" is harmless when the question describes a real observation.
fn asks_only_status(question: &str) -> bool {
    let text = question
        .trim()
        .trim_end_matches(['?', '.', '!'])
        .to_ascii_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    matches!(
        words.as_slice(),
        [
            "is",
            "the" | "this",
            "task",
            "done" | "complete" | "completed" | "finished"
        ] | [
            "has",
            "the" | "this",
            "task",
            "been",
            "completed" | "finished"
        ] | ["has", "the" | "this", "task", "finished"]
    )
}

fn statement(statement: Statement, mask: &af_egress::TextMask) -> DurableTaskStatement {
    DurableTaskStatement {
        id: statement.id,
        question: mask.mask_owned(statement.question),
        criteria: NoulCriteria {
            yes: mask.mask_owned(statement.yes),
            no: mask.mask_owned(statement.no),
        },
    }
}
