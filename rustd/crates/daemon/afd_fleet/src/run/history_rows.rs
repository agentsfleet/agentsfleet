//! Stored thread and tool-call rows and their conversion into wire turns.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_core::turn::status;
use af_wire::run::{ANSWER_FAILED, ANSWER_FAILED_END, ANSWER_NONE, EarlierCall, TaskLabel, Turn};
use af_wire::tool_detail::ItemStatus;
use af_wire::tool_trace::fenced_call_id;
use af_wire::turn::{TurnKind, message_of};
use jiff::Timestamp;

/// One finished turn of a fleet's thread, as the history read selects it.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct FinishedTurn {
    /// The turn.
    pub turn_id: Uuid7,
    /// When it came in: half of the cursor the next page reads before.
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub created_at: Timestamp,
    /// Its place in the thread, which a saved summary's watermark counts in.
    pub sequence: i64,
    /// The producer recorded on the thread.
    pub actor: String,
    /// The kind the thread recorded when the turn entered.
    pub kind: String,
    /// How it ended: processed, failed, on a question or on a timer.
    pub status: String,
    /// The failure a failed turn ended on.
    pub failure_reason: Option<String>,
    /// The trigger payload as stored, serialized to text.
    pub request_json: String,
    /// The fleet's answer; none from a run that left no reply.
    pub answer_text: Option<String>,
    /// The task whose run the turn was; none for the fleet's own turns.
    pub durable_task_id: Option<Uuid7>,
    /// That task's title, present with its id.
    pub task_title: Option<String>,
}

/// One tool call a turn's run made, as the history read selects it.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CallRow {
    /// The turn newest when the call's step began.
    pub turn_id: Uuid7,
    /// The fence of the run that made it.
    pub fencing_token: i64,
    /// Its number in that run.
    pub sequence: i64,
    /// The tool it called.
    pub tool: String,
    /// How it ended, as `af_wire::tool_detail::ItemStatus` spells it.
    pub status: String,
    /// Its arguments, serialized to text.
    pub arguments: String,
    /// What it returned.
    pub output: String,
}

impl FinishedTurn {
    /// The bytes of text the row stored: what the read counts toward one frame.
    pub(super) fn stored_bytes(&self) -> usize {
        self.request_json.len()
            + self.actor.len()
            + self.kind.len()
            + self.answer_text.as_ref().map_or(0, String::len)
            + self.task_title.as_ref().map_or(0, String::len)
    }
}

impl CallRow {
    /// The bytes of text the call stored.
    pub(super) const fn stored_bytes(&self) -> usize {
        self.tool.len() + self.arguments.len() + self.output.len()
    }
}

/// One finished row as a turn, carrying `calls`; a row still running,
/// queued or refused at a gate is no turn.
pub(super) fn turn(row: FinishedTurn, calls: Vec<CallRow>) -> Option<Turn<'static>> {
    let answer = match row.status.as_str() {
        // A question's text and what a run said before it slept are its answer.
        status::PROCESSED | status::WAITING | status::SLEEPING => {
            row.answer_text.unwrap_or_else(|| ANSWER_NONE.to_owned())
        }
        status::FLEET_ERROR => {
            let label = row.failure_reason.as_deref().unwrap_or(status::FLEET_ERROR);
            format!("{ANSWER_FAILED}{label}{ANSWER_FAILED_END}")
        }
        _unfinished => return None,
    };
    let event_type = TurnKind::parse(&row.kind);
    let task = row
        .durable_task_id
        .zip(row.task_title)
        .map(|(id, title)| TaskLabel {
            durable_task_id: Cow::Owned(id.into()),
            title: Cow::Owned(title),
        });
    Some(Turn {
        sequence: u64::try_from(row.sequence).unwrap_or_default(),
        actor: Cow::Owned(row.actor),
        event_type,
        message: Cow::Owned(message_of(&row.request_json).into_owned()),
        uploads: if event_type == Some(TurnKind::Chat) {
            af_wire::turn::uploads_of(&row.request_json)
                .into_iter()
                .map(|id| af_wire::run::RunUpload {
                    id,
                    name: None,
                    media_type: String::new(),
                    size_bytes: 0,
                    sha256: String::new(),
                    url: None,
                })
                .collect()
        } else {
            Vec::new()
        },
        calls: calls.into_iter().filter_map(call).collect(),
        answer: Cow::Owned(answer),
        task,
    })
}

/// One stored call as the model reads it again; a status this build does
/// not spell is no call, as the item detail refuses it.
pub(in crate::run) fn call(row: CallRow) -> Option<EarlierCall<'static>> {
    let status = ItemStatus::parse(&row.status)?;
    // The record verb stores an object; anything else reads as no arguments.
    let arguments = serde_json::from_str(&row.arguments).unwrap_or_default();
    Some(EarlierCall {
        call_id: Cow::Owned(fenced_call_id(row.fencing_token, &row.sequence.to_string())),
        tool: Cow::Owned(row.tool),
        arguments,
        output: Cow::Owned(row.output),
        status,
    })
}
