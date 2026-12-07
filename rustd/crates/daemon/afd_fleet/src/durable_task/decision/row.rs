//! Retained financial identity is independent of cascading private payloads.

use af_core::id::Uuid7;
use af_wire::{
    decision::{DecisionAssignment, DecisionRequest, DecisionUsage},
    durable_task::{DecisionCallState, DecisionReceipt, DecisionUnavailableCause},
};
use serde::Deserialize;
use sqlx::{PgConnection, Postgres, postgres::PgArguments, query::QueryAs, types::Json};

use super::{
    context::{AssessedContext, AssessmentKey},
    quote::FrozenQuote,
    sql,
};
use crate::{
    Result,
    error::{Error, ErrorKind, query},
};

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Call {
    pub id: Uuid7,
    pub original_runner_id: Uuid7,
    pub original_run_id: Uuid7,
    pub source_turn_id: Uuid7,
    pub fleet_id: Uuid7,
    pub workspace_id: Uuid7,
    pub tenant_id: Uuid7,
    pub durable_task_id: Option<Uuid7>,
    pub durable_task_generation: Option<i64>,
    pub fencing_token: i64,
    pub request_digest: String,
    pub assessment_id: Uuid7,
    pub action_group_id: Uuid7,
    pub context_digest: String,
    #[sqlx(try_from = "i16")]
    pub attempt_number: u8,
    pub retry_of_decision_call_id: Option<Uuid7>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub logical_expires_at: jiff::Timestamp,
    pub purpose: String,
    pub status: String,
    pub provider: String,
    pub fleet_name: String,
    pub profile_snapshot: Json<DecisionAssignment>,
    pub price_snapshot: Json<FrozenQuote>,
    pub context_snapshot: Json<AssessedContext>,
    pub usage_sequence: i64,
    pub reserved_nanos: i64,
    pub issued: bool,
    pub accounted: bool,
    pub known_usage: Option<Json<DecisionUsage>>,
    pub charged_nanos: Option<i64>,
    pub canonical_receipt_digest: Option<String>,
    pub failure_receipt_digest: Option<String>,
    pub failure_reason: Option<Json<DecisionUnavailableCause>>,
    pub failure_age_ms: Option<i64>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub created_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
pub(super) struct Payload {
    pub request: Json<DecisionRequest>,
    pub result: Option<Json<DecisionReceipt>>,
}

#[derive(Clone, Copy)]
pub(super) enum Lookup<'a> {
    Id(&'a Uuid7),
    Operation {
        run: &'a Uuid7,
        operation: &'a Uuid7,
    },
    Assessment {
        key: &'a AssessmentKey,
        attempt: i16,
    },
}

pub(super) async fn find(
    connection: &mut PgConnection,
    lookup: Lookup<'_>,
) -> Result<Option<Call>> {
    statement(sql::FIND_CALL, lookup)
        .fetch_optional(connection)
        .await
        .map_err(query("lock retained physical decision"))
}

pub(super) async fn read_on(connection: &mut PgConnection, id: &Uuid7) -> Result<Option<Call>> {
    read(connection, Lookup::Id(id)).await
}

/// The saved call `lookup` names, read with no lock on the caller's connection.
pub(super) async fn read(
    connection: &mut PgConnection,
    lookup: Lookup<'_>,
) -> Result<Option<Call>> {
    statement(sql::PEEK_CALL, lookup)
        .fetch_optional(connection)
        .await
        .map_err(query("read retained physical decision"))
}

pub(super) async fn peek(
    tasks: &crate::durable_task::DurableTasks,
    lookup: Lookup<'_>,
) -> Result<Option<Call>> {
    Ok(crate::durable_task::fetch::rows(
        tasks.runs.pool(),
        statement(sql::PEEK_CALL, lookup),
        "read retained physical decision",
        tasks.times().read_timeout,
    )
    .await?
    .into_iter()
    .next())
}

fn statement<'a>(
    sql: &'static str,
    lookup: Lookup<'a>,
) -> QueryAs<'a, Postgres, Call, PgArguments> {
    let (id, run, operation, task, generation, action_group, digest, attempt) = match lookup {
        Lookup::Id(id) => (Some(id), None, None, None, None, None, None, None),
        Lookup::Operation { run, operation } => (
            None,
            Some(run),
            Some(operation),
            None,
            None,
            None,
            None,
            None,
        ),
        Lookup::Assessment { key, attempt } => (
            None,
            None,
            None,
            Some(&key.durable_task_id),
            Some(key.durable_task_generation),
            Some(&key.action_group_id),
            Some(key.context_digest.as_str()),
            Some(attempt),
        ),
    };
    sqlx::query_as(sql)
        .bind(id)
        .bind(run)
        .bind(operation)
        .bind(task)
        .bind(generation)
        .bind(action_group)
        .bind(digest)
        .bind(attempt)
}

pub(super) async fn payload(
    connection: &mut PgConnection,
    call: &Uuid7,
) -> Result<Option<Payload>> {
    sqlx::query_as(sql::PAYLOAD)
        .bind(call)
        .fetch_optional(connection)
        .await
        .map_err(query("read private saved decision payload"))
}

pub(super) async fn saved_payload(
    tasks: &crate::durable_task::DurableTasks,
    call: &Uuid7,
) -> Result<Option<Payload>> {
    Ok(crate::durable_task::fetch::rows(
        tasks.runs.pool(),
        sqlx::query_as(sql::PAYLOAD).bind(call),
        "read saved private decision data",
        tasks.times().read_timeout,
    )
    .await?
    .into_iter()
    .next())
}

impl Call {
    pub(super) fn state(&self) -> Result<DecisionCallState> {
        DecisionCallState::deserialize(serde::de::value::StrDeserializer::new(self.status.as_str()))
            .map_err(|source| Error::from(ErrorKind::DurableTaskState { source }))
    }

    pub(super) fn matches_key(&self, key: &AssessmentKey) -> bool {
        self.durable_task_id.as_ref() == Some(&key.durable_task_id)
            && self.durable_task_generation == Some(key.durable_task_generation)
            && self.action_group_id == key.action_group_id
            && self.context_digest == key.context_digest
    }

    pub(super) fn owned_by(&self, run: crate::durable_task::DurableTaskRun<'_>) -> bool {
        self.original_runner_id == run.runner_id.as_str()
            && self.original_run_id == run.run_id.as_str()
            && u64::try_from(self.fencing_token).ok() == Some(run.fencing_token)
    }
}
