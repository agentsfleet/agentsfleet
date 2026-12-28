//! Safe-boundary reads use the source conversation and the existing fleet thread.

mod recover;

use af_core::id::Uuid7;
use af_core::paging::Cursor;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskAcceptedInput, DurableTaskAcceptedInterpretation,
    DurableTaskCandidatePullRequest, DurableTaskCheck, DurableTaskEffectState,
    DurableTaskHumanInput, DurableTaskInputCandidate, DurableTaskInputsQuery,
    DurableTaskInputsResponse, DurableTaskTarget,
};

use super::{DurableTaskRefusal, DurableTaskRun, DurableTasks, accept, guard, row, transaction};
use crate::{
    Result,
    error::{query, rejected},
};

const CONTEXT_CHAT_INPUTS: &str = "read chat durable-task inputs";
const CHAT_INPUTS_READ: &str = include_str!("../sql/chat_inputs_read.sql");

const ROW_KIND_SOURCE: &str = "current_source";
const ROW_KIND_PENDING: &str = "pending_human";
const ROW_KIND_RECOVERED: &str = "recovered_item";
const ROW_KIND_CANDIDATE: &str = "candidate";

struct Human {
    id: Uuid7,
    sequence: i64,
    request_json: String,
    producer: String,
}

#[derive(sqlx::FromRow)]
pub(crate) struct Candidate {
    pub(crate) id: Uuid7,
    pub(crate) title: String,
    pub(crate) state: String,
    pub(crate) generation: i64,
    pub(crate) target: String,
    pub(crate) wait_checks: Option<String>,
    pub(crate) last_commit: Option<String>,
    pub(crate) last_answer: Option<String>,
}

#[derive(sqlx::FromRow)]
struct InputRow {
    source_turn_id: Uuid7,
    item_id: Uuid7,
    durable_task_id: Uuid7,
    generation: i64,
    sequence: i64,
    action: String,
    accepted_text: String,
    interpretation: String,
    applied: bool,
    response_text: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ChatInputsReadRow {
    row_kind: String,
    turn_id: Option<Uuid7>,
    actor: Option<String>,
    producer: Option<String>,
    request_json: Option<String>,
    slack_person_allowed: Option<bool>,
    sequence: Option<i64>,
    item_id: Option<Uuid7>,
    durable_task_id: Option<Uuid7>,
    generation: Option<i64>,
    action: Option<String>,
    accepted_text: Option<String>,
    interpretation: Option<String>,
    response_text: Option<String>,
    title: Option<String>,
    state: Option<String>,
    target: Option<String>,
    wait_checks: Option<String>,
    last_commit: Option<String>,
    last_answer: Option<String>,
}

#[derive(Default)]
struct RawChatRows {
    source: Option<accept::source::Source>,
    humans: Vec<Human>,
    recovered: Vec<recover::InterpretationRow>,
    candidates: Vec<Candidate>,
}

struct ChatInputs {
    current_message: Option<String>,
    inputs: Vec<DurableTaskHumanInput>,
    current_interpretation: Option<DurableTaskAcceptedInterpretation>,
    candidates: Vec<DurableTaskInputCandidate>,
    next_cursor: Option<String>,
}

pub(super) async fn read(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    input: &garde::Valid<DurableTaskInputsQuery>,
) -> Result<DurableTaskInputsResponse<'static>> {
    let after = cursor(input.starting_after.as_deref())?;
    let limit =
        usize::try_from(input.limit).map_err(|_overflow| rejected("Invalid task input limit"))?;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let current = guard::replay_run(&mut tx, run).await?;
    let current_durable_task = guard::context(&mut tx, &current).await?;
    let accepted_inputs = accepted(&mut tx, &current, input).await?;
    // A task run only consumes accepted inputs bound to it (M265_002 NEW-3);
    // skip dead human-queue, recovery, and candidate reads on task runs (-4 RT).
    // A chat run folds all four post-lock reads into one MVCC `UNION ALL` query.
    let ChatInputs {
        current_message,
        inputs,
        current_interpretation,
        candidates,
        next_cursor,
    } = if current.durable_task_id.is_some() {
        ChatInputs {
            current_message: None,
            inputs: Vec::new(),
            current_interpretation: None,
            candidates: Vec::new(),
            next_cursor: None,
        }
    } else {
        read_chat_inputs(&mut tx, &current, after, limit, run).await?
    };
    let execution_deadline = current.execution_deadline();
    tx.commit().await.map_err(query("finish task input read"))?;
    transaction::recycle(connection);
    Ok(DurableTaskInputsResponse {
        source_turn_id: current.source_turn_id.into(),
        current_message,
        inputs,
        accepted_inputs,
        current_durable_task,
        execution_deadline,
        current_interpretation,
        durable_tasks: candidates,
        next_cursor,
    })
}

async fn read_chat_inputs(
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

fn decode_chat_rows(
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
    let (Some(id), Some(title), Some(state), Some(generation), Some(target)) = (
        row.durable_task_id,
        row.title,
        row.state,
        row.generation,
        row.target,
    ) else {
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
    })
}

fn cursor(value: Option<&str>) -> Result<i64> {
    let Some(value) = value else {
        return Ok(0);
    };
    let Cursor::Text { value, id } =
        Cursor::parse(value).map_err(|_invalid| rejected("Invalid task input cursor"))?
    else {
        return Err(rejected("Invalid task input cursor"));
    };
    Uuid7::parse(&id).map_err(|_invalid| rejected("Invalid task input cursor"))?;
    value
        .parse::<i64>()
        .ok()
        .filter(|value| *value >= 0)
        .ok_or_else(|| rejected("Invalid task input cursor"))
}

async fn accepted(
    connection: &mut sqlx::PgConnection,
    current: &guard::RunRow,
    input: &garde::Valid<DurableTaskInputsQuery>,
) -> Result<Vec<DurableTaskAcceptedInput>> {
    if current.durable_task_id.is_none() {
        return Ok(Vec::new());
    }
    let accepted: Vec<InputRow> = sqlx::query_as(include_str!("../sql/accepted_inputs.sql"))
        .bind(&current.durable_task_id)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .bind(i64::MAX)
        // `garde` bounds the cursor at `i64::MAX`, so the cast is exact.
        .bind(input.after_input_sequence.map(u64::cast_signed))
        .fetch_all(&mut *connection)
        .await
        .map_err(query(
            "recover accepted inputs beyond the incorporated cursor",
        ))?;
    accepted
        .into_iter()
        .map(DurableTaskAcceptedInput::try_from)
        .collect()
}

impl TryFrom<InputRow> for DurableTaskAcceptedInput {
    type Error = crate::Error;

    fn try_from(item: InputRow) -> Result<Self> {
        Ok(Self {
            source_turn_id: item.source_turn_id.into(),
            item_id: item.item_id.into(),
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: item.durable_task_id.into(),
                generation: row::counter(item.generation, "task generation")?,
            },
            sequence: row::counter(item.sequence, "input sequence")?,
            action: row::action(&item.action)?,
            accepted_text: item.accepted_text,
            interpretation: item.interpretation,
            applied: item.applied,
            response_text: item.response_text,
        })
    }
}

/// `fleet`'s unfinished tasks, newest first: what a run's model names when a
/// person's message steers one.
///
/// # Errors
/// A statement that would not run, or a stored state or counter this build
/// cannot read.
pub(crate) async fn unfinished(
    connection: &mut sqlx::PgConnection,
    fleet: &Uuid7,
    workspace: &Uuid7,
) -> Result<Vec<DurableTaskInputCandidate>> {
    let candidates: Vec<Candidate> = sqlx::query_as(include_str!("../sql/input_candidates.sql"))
        .bind(fleet)
        .bind(workspace)
        .bind(DurableTaskEffectState::Confirmed.as_str())
        .fetch_all(connection)
        .await
        .map_err(query("read a fleet's unfinished tasks"))?;
    candidates.into_iter().map(decode_candidate).collect()
}

pub(crate) fn decode_candidate(candidate: Candidate) -> Result<DurableTaskInputCandidate> {
    let pull_request = match serde_json::from_str::<DurableTaskTarget>(&candidate.target) {
        Ok(DurableTaskTarget::ExistingPr {
            repository,
            number,
            url,
            ..
        }) => Some(DurableTaskCandidatePullRequest {
            repository,
            number,
            url,
        }),
        _ => None,
    };
    let checks: Vec<DurableTaskCheck> = candidate
        .wait_checks
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    Ok(DurableTaskInputCandidate {
        durable_task_id: candidate.id.into(),
        title: candidate.title,
        state: row::state(&candidate.state)?,
        generation: row::counter(candidate.generation, "generation")?,
        pull_request,
        last_commit: candidate.last_commit,
        checks,
        last_answer: candidate.last_answer,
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
    recovered: &mut std::collections::BTreeMap<Uuid7, DurableTaskAcceptedInterpretation>,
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

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
