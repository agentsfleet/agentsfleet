//! Folded chat-run input query and row decoding for durable tasks.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_core::paging::Cursor;
use af_wire::durable_task::{
    DurableTaskAcceptedInterpretation, DurableTaskEffectState, DurableTaskHumanInput,
    DurableTaskInputCandidate,
};

use super::super::{DurableTaskRefusal, DurableTaskRun, accept, guard, row};
use super::{Candidate, decode_candidate, recover};
use crate::{Result, error::query};

const CONTEXT_CHAT_INPUTS: &str = "read chat durable-task inputs";
const CHAT_INPUTS_READ: &str = include_str!("../sql/chat_inputs_read.sql");

pub(super) const ROW_KIND_SOURCE: &str = "current_source";
pub(super) const ROW_KIND_PENDING: &str = "pending_human";
pub(super) const ROW_KIND_RECOVERED: &str = "recovered_item";
pub(super) const ROW_KIND_CANDIDATE: &str = "candidate";

struct Human {
    id: Uuid7,
    sequence: i64,
    request_json: String,
    producer: String,
}

#[derive(sqlx::FromRow)]
pub(super) struct ChatInputsReadRow {
    pub(super) row_kind: String,
    pub(super) turn_id: Option<Uuid7>,
    pub(super) actor: Option<String>,
    pub(super) producer: Option<String>,
    pub(super) request_json: Option<String>,
    pub(super) slack_person_allowed: Option<bool>,
    pub(super) sequence: Option<i64>,
    pub(super) item_id: Option<Uuid7>,
    pub(super) durable_task_id: Option<Uuid7>,
    pub(super) generation: Option<i64>,
    pub(super) action: Option<String>,
    pub(super) accepted_text: Option<String>,
    pub(super) interpretation: Option<String>,
    pub(super) response_text: Option<String>,
    pub(super) title: Option<String>,
    pub(super) state: Option<String>,
    pub(super) target: Option<String>,
    pub(super) wait_checks: Option<String>,
    pub(super) last_commit: Option<String>,
    pub(super) last_answer: Option<String>,
    pub(super) checkpoint_available: Option<bool>,
}

#[derive(Default)]
struct RawChatRows {
    source: Option<accept::source::Source>,
    humans: Vec<Human>,
    recovered: Vec<recover::InterpretationRow>,
    candidates: Vec<Candidate>,
}

#[derive(Default)]
pub(super) struct ChatInputs {
    pub(super) current_message: Option<String>,
    pub(super) inputs: Vec<DurableTaskHumanInput>,
    pub(super) current_interpretation: Option<DurableTaskAcceptedInterpretation>,
    pub(super) candidates: Vec<DurableTaskInputCandidate>,
    pub(super) next_cursor: Option<String>,
}

pub(super) async fn read_chat_inputs(
    connection: &mut sqlx::PgConnection,
    current: &guard::RunRow,
    after: i64,
    limit: usize,
    run: DurableTaskRun<'_>,
) -> Result<ChatInputs> {
    let page_limit = row::sql_counter(limit, "input batch limit")?;
    let rows: Vec<ChatInputsReadRow> = sqlx::query_as(CHAT_INPUTS_READ)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .bind(&current.source_turn_id)
        .bind(af_core::turn::status::WAITING)
        .bind(afd_turns::Producer::Steer.as_str())
        .bind(afd_turns::view::ACTOR_MACHINE)
        .bind(format!("{}%", afd_turns::view::ACTOR_PREFIX))
        .bind(after)
        .bind(page_limit)
        .bind(page_limit + 1)
        .bind(run.run_id)
        .bind(current.fence)
        .bind(crate::run::sql::RUN_STATUS_ACTIVE)
        .bind(afd_turns::Producer::SlackMention.as_str())
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(accept::NO_INTERPRETATION)
        .bind(DurableTaskEffectState::Confirmed.as_str())
        .bind(ROW_KIND_SOURCE)
        .bind(ROW_KIND_PENDING)
        .bind(ROW_KIND_RECOVERED)
        .bind(ROW_KIND_CANDIDATE)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT_CHAT_INPUTS))?;
    decode_chat_rows(rows, &current.source_turn_id, limit)
}

pub(super) fn decode_chat_rows(
    rows: Vec<ChatInputsReadRow>,
    source_turn_id: &Uuid7,
    limit: usize,
) -> Result<ChatInputs> {
    let mut raw = RawChatRows::default();
    for row in rows {
        match row.row_kind.as_str() {
            ROW_KIND_SOURCE => raw.source = Some(decode_source_row(row)?),
            ROW_KIND_PENDING => raw.humans.push(decode_pending_row(row)?),
            ROW_KIND_RECOVERED => raw.recovered.push(decode_recovered_row(row)?),
            ROW_KIND_CANDIDATE => raw.candidates.push(decode_candidate_row(row)?),
            _ => {}
        }
    }
    let Some(source) = raw.source else {
        return Err(DurableTaskRefusal::NotFound.into());
    };
    let current_message = if accept::source::check_start(&source).is_ok() {
        Some(source.message()?.into_owned())
    } else {
        None
    };
    let (humans, next_cursor) = human_page(raw.humans, limit);
    let mut recovered = recover::assemble(raw.recovered)?;
    let current_interpretation = recovered.remove(source_turn_id);
    let inputs = human_inputs(humans, &mut recovered)?;
    let candidates = raw
        .candidates
        .into_iter()
        .map(decode_candidate)
        .collect::<Result<Vec<_>>>()?;
    Ok(ChatInputs {
        current_message,
        inputs,
        current_interpretation,
        candidates,
        next_cursor,
    })
}

fn missing_column(detail: &'static str) -> crate::Error {
    query(CONTEXT_CHAT_INPUTS)(sqlx::Error::Decode(detail.into()))
}

fn decode_source_row(row: ChatInputsReadRow) -> Result<accept::source::Source> {
    let (Some(actor), Some(producer), Some(request_json), Some(slack_person_allowed)) = (
        row.actor,
        row.producer,
        row.request_json,
        row.slack_person_allowed,
    ) else {
        return Err(missing_column("current_source row missing required column"));
    };
    Ok(accept::source::Source::for_start_check(
        actor,
        producer,
        slack_person_allowed,
        request_json,
    ))
}

fn decode_pending_row(row: ChatInputsReadRow) -> Result<Human> {
    let (Some(id), Some(sequence), Some(request_json), Some(producer)) =
        (row.turn_id, row.sequence, row.request_json, row.producer)
    else {
        return Err(missing_column("pending_human row missing required column"));
    };
    Ok(Human {
        id,
        sequence,
        request_json,
        producer,
    })
}

fn decode_recovered_row(row: ChatInputsReadRow) -> Result<recover::InterpretationRow> {
    let (
        Some(source_turn_id),
        Some(source_producer),
        Some(source_request_json),
        Some(item_id),
        Some(durable_task_id),
        Some(action),
        Some(accepted_text),
        Some(interpretation),
    ) = (
        row.turn_id,
        row.producer,
        row.request_json,
        row.item_id,
        row.durable_task_id,
        row.action,
        row.accepted_text,
        row.interpretation,
    )
    else {
        return Err(missing_column("recovered_item row missing required column"));
    };
    Ok(recover::InterpretationRow {
        source_turn_id,
        source_producer,
        source_request_json,
        item_id,
        durable_task_id,
        generation: row.generation,
        input_sequence: row.sequence,
        action,
        accepted_text,
        interpretation,
        response_text: row.response_text,
    })
}

fn decode_candidate_row(row: ChatInputsReadRow) -> Result<Candidate> {
    let (
        Some(id),
        Some(title),
        Some(state),
        Some(generation),
        Some(target),
        Some(checkpoint_available),
    ) = (
        row.durable_task_id,
        row.title,
        row.state,
        row.generation,
        row.target,
        row.checkpoint_available,
    )
    else {
        return Err(missing_column("candidate row missing required column"));
    };
    Ok(Candidate {
        id,
        title,
        state,
        generation,
        target,
        wait_checks: row.wait_checks,
        last_commit: row.last_commit,
        last_answer: row.last_answer,
        checkpoint_available,
    })
}

fn human_page(mut humans: Vec<Human>, limit: usize) -> (Vec<Human>, Option<String>) {
    let more = humans.len() > limit;
    if more {
        humans.pop();
    }
    let next_cursor = more.then(|| humans.last()).flatten().map(|last| {
        Cursor::Text {
            value: last.sequence.to_string(),
            id: last.id.clone().into(),
        }
        .to_string()
    });
    (humans, next_cursor)
}

fn human_inputs(
    humans: Vec<Human>,
    recovered: &mut BTreeMap<Uuid7, DurableTaskAcceptedInterpretation>,
) -> Result<Vec<DurableTaskHumanInput>> {
    let inputs = humans
        .into_iter()
        .map(|source| {
            Ok(DurableTaskHumanInput {
                accepted: recovered.remove(&source.id),
                source_turn_id: source.id.into(),
                sequence: row::counter(source.sequence, "input sequence")?,
                message: accept::source::message_for(&source.producer, &source.request_json)?
                    .into_owned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(inputs)
}
